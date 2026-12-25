#!/usr/bin/env python3
from __future__ import annotations
import argparse, contextlib, csv, errno, functools, hashlib, hmac, io, json, os, re, secrets, signal, socket, stat, string, subprocess, sys, tempfile, threading, time, uuid
from datetime import datetime, timezone
from pathlib import Path, PurePosixPath
try: import fcntl
except ImportError: fcntl=None

# Mailbox content is UTF-8 on disk, but Python encodes stdout with the locale
# codepage when it is a pipe rather than a console — cp1252 on a default Windows
# install. A peer message containing an arrow or an em-dash then killed `watch`
# with UnicodeEncodeError, and the exit code was 1: indistinguishable from a
# benign watch timeout. Relay the bytes the mailbox actually holds.
for _s in (sys.stdout, sys.stderr):
    try: _s.reconfigure(encoding="utf-8", errors="replace")
    except (AttributeError, ValueError, OSError): pass

ROLES=("claude","codex")
# The only defined value of the actor claim (M-8): self-asserted by whoever ran
# the command, never an identity and never authority.
ACTORS={"human"}
KINDS={"HELLO","PLAN","CHALLENGE","DESIGN_AGREED","CHECKPOINT","STOP","STEER","NOTE","QUESTION","ANSWER","REVIEW_REQUEST","VERDICT","HANDOFF_OFFER","HANDOFF_ACCEPT","ESCALATE","COMPLETE"}
HEALTH={"not_joined","ready","working","waiting","rate_limited","paused","offline"}
PAIR_DIR=".pair-programming"
COMPANION_FILE=".pair-companion.json"
PAIRIGNORE=".pairignore"
# Which backend a mailbox was started on, recorded once inside the mailbox. A
# mailbox predating this file has no marker and reads as "git", which is what it
# was, so existing sessions keep working unchanged.
VCS_FILE="vcs.json"
TERMINAL={"completed","abandoned"}
EXCLUDE_MARK="# added by pair-programming; removed by `pair.py purge`"
NO_EOL_NOTE=" (this file had no trailing newline; purge restores that)"
# Exactly the two lines this tool writes. A prefix test would have claimed any
# user comment that merely began the same way — including an annotated copy of
# our own marker — and then deleted their rule as ours.
TOOL_MARKS=(EXCLUDE_MARK,EXCLUDE_MARK+NO_EOL_NOTE)
# What this build can honour, advertised by `start` and `join`. Acknowledged
# delivery is negotiated, never assumed: a peer on an older build ignores the
# session field and would keep advancing its cursor on print, so a session only
# switches to `ack` once both roles have advertised it.
CAPS=["ack"]
# The mailbox protocol this build speaks (references/spec.md), and the optional
# features it implements. A record may name features it `requires`; an unknown
# one, or another major version, is refused rather than guessed at.
PROTOCOL="1.4"
FEATURES=frozenset({"quota-takeover","strict-signoff","participant-instances","review-snapshot","native-waiter-off","standby-seat","standby-pool","host-agy","standby-change"})
# A clue for the waiting agent: silence has causes the harness cannot see (an
# exhausted quota, a Codex turn that ended with no notifier, a closed terminal).
STALE_HINT="hint=ask-user-to-check-peer"
# How `complete` and `next-unit` read a VERDICT (spec M-6, M-6a). `start`
# freezes one on the session record; a record without one predates 1.3 and is
# legacy, so no existing session is ever reinterpreted.
SIGNOFFS=("strict","legacy")
# Identities a session may be made of, and the historic pair. A legacy-signoff
# session of exactly the historic pair keeps schema 1 for its whole life: the
# legacy file layout (JSON `active.json`, `session.json`) and never the
# schema-2 keys (`schema`, `participants`). Newer builds may add keys older
# builds ignore. Anything else, every strict session included, is schema 2,
# which an older build must not be able to open (see `MB.point`).
PARTICIPANTS=("claude","codex","localpilot","agy")
HISTORIC=("claude","codex")
# Hosts whose accounts read their own quota, so only they can share a reviewer
# seat: the seat moves on quota readings (spec T-6).
SEAT_HOSTS=("codex","agy")
PARTICIPANT_RE="(?:"+"|".join(PARTICIPANTS)+")(?:-[a-z0-9]{1,32})?"

def participant(value):
    """Host or bounded host-instance name; safe as a mailbox path segment."""
    if not re.fullmatch(PARTICIPANT_RE, value):
        raise argparse.ArgumentTypeError("participant must be a host or host-instance (lowercase letters/digits, at most 32 suffix characters)")
    return value

SESSION_V1="session.json"
SESSION_V2="session.v2.json"
ACTIVE_V1="active.json"
ACTIVE_V2="active.v2.json"
# Deliberately not JSON. An older build parses active.json on every command
# that could create, join or change a session, so a schema-2 session makes it
# stop with a decode error instead of reading two of three participants.
SENTINEL_PREFIX="N-PARTY SESSION "

def schema(s): return int(s.get("schema") or 1)

def participants(s):
    """The session's identities, in their fixed order. Schema 1 derives them."""
    return list(s.get("participants") or (s["driver"],s["navigator"]))

def journal_roles(s):
    """Every role whose journal belongs to the session: its participants, then
    each standby `remove-standby` took out (T-8), whose journal stays."""
    ps=participants(s); return ps+[r for r in s.get("former_participants") or [] if r not in ps]

def session_file(d,want=None):
    """The one session file in a session directory.

    No valid directory holds both files. One that does is ambiguous, and which
    record a reader sees must never depend on which name it happened to try
    first, so it is refused. `want` (1 or 2) is the schema the caller's pointer
    names; the file must match it."""
    v1,v2=(d/SESSION_V1).exists(),(d/SESSION_V2).exists()
    if v1 and v2: raise SystemExit(f"ambiguous session directory {d.name!r}: holds both {SESSION_V1} and {SESSION_V2}")
    if want==1: return d/SESSION_V1
    if want==2: return d/SESSION_V2
    return d/SESSION_V2 if v2 else d/SESSION_V1

def now(): return datetime.now(timezone.utc).isoformat(timespec="seconds").replace("+00:00","Z")
# The only kind `post --broadcast` accepts. Authority notices (handoff, unit
# close) are broadcast only by their own validated commands, never by a post,
# so no participant can forge one; the join notice is internal.
BROADCAST_KINDS={"ESCALATE"}

# Characters that str.splitlines() treats as line breaks but json.dumps(...,
# ensure_ascii=False) leaves raw inside strings. Unescaped, a body holding one
# splits its journal record in two, both halves fail to parse, and the message
# vanishes without an error.
RAW_BREAKS={"\u2028":"\\u2028","\u2029":"\\u2029","\x85":"\\u0085"}

def journal_record(m):
    """One journal line: compact JSON with every raw line-break escaped."""
    line=json.dumps(m,ensure_ascii=False,separators=(",",":"))
    for raw,esc in RAW_BREAKS.items(): line=line.replace(raw,esc)
    return line+"\n"

def journal_lines(p):
    """A journal's lines, split on "\n" only, so a record written by an older
    build with a raw U+2028, U+2029 or U+0085 in it still reads as one record.

    The bytes are split first and each line is decoded on its own: a crash can
    cut a multi-byte character in half, and decoding the whole file then failed
    for every reader, including the writer about to seal that very tail. A line
    that is not valid UTF-8 comes back as None, an invalid line."""
    out=[]
    for raw in p.read_bytes().split(b"\n"):
        try: out.append(raw.decode("utf-8"))
        except UnicodeDecodeError: out.append(None)
    return out

def check_protocol(rec,where):
    """`rec` unchanged, or a refusal if it needs a protocol this build lacks.

    A missing version is 1.0, the protocol every earlier build spoke. Another
    major version, or a required feature this build does not know, fails closed:
    operating a session by rules it does not understand is how state gets
    corrupted quietly. An unknown minor version is additive by definition, so it
    is accepted, and so is any optional key."""
    if not isinstance(rec,dict): return rec
    v=rec.get("protocol")
    if v is not None:
        major=str(v).split(".",1)[0]
        if major!=PROTOCOL.split(".",1)[0]:
            raise SystemExit(f"{where} uses protocol {v}; this build speaks {PROTOCOL.split('.',1)[0]}.x. "
                             "Use a build that supports it; nothing was changed")
    unknown=[f for f in (rec.get("requires") or []) if f not in FEATURES]
    if unknown:
        raise SystemExit(f"{where} requires {', '.join(map(str,unknown))}, which this build does not support; nothing was changed")
    return rec

def check_session(rec,where,envelope):
    """check_protocol for a session record, then its sign-off policy.

    `envelope` is the schema of the files the record was read through: the
    pointer's, or 2 for `session.v2.json`. A strict record is shaped so that
    the older builds that can refuse it do: a versioned build (44892a1 and
    later) without the feature through `requires` (V-3), and a build from
    before schema 2 (before 8ca173f) at the S-7 sentinel. Builds in between
    read neither and are not stopped (spec V-4). A record that claims strict
    sign-off any other way is refused, never read as legacy: a build that
    skipped the claim would close on a prefix AGREE."""
    check_protocol(rec,where)
    if not isinstance(rec,dict): return rec
    pol=rec.get("signoff"); req="strict-signoff" in (rec.get("requires") or [])
    if pol is not None and pol not in SIGNOFFS:
        raise SystemExit(f"{where} records sign-off policy {pol!r}, which this build does not know; nothing was changed")
    if (pol=="strict" or req) and not (pol=="strict" and req and envelope==2 and schema(rec)==2):
        raise SystemExit(f"{where} carries an inconsistent strict sign-off claim (signoff={pol}, requires strict-signoff="
                         f"{'yes' if req else 'no'}, schema {schema(rec)}, read as schema {envelope}); a strict session records "
                         "signoff=strict, requires strict-signoff and is schema 2, or an older build would close it on a prefix "
                         "AGREE. It is refused; nothing was changed")
    return rec

def envelope_of(d):
    """The schema of the session file a session directory holds (check_session)."""
    return 2 if session_file(d).name==SESSION_V2 else 1

def _record(line):
    """The JSON object on a journal line, or None for an invalid line. A record
    that needs a protocol this build lacks is refused, not skipped."""
    if line is None: return None
    try: m=json.loads(line)
    except json.JSONDecodeError: return None
    return check_protocol(m,"a journal record") if isinstance(m,dict) else None

def journal_records(p):
    """Every valid record in a journal, in file order. A line that is blank,
    is not UTF-8, is not JSON, or is JSON but not an object is skipped: `null`
    or a bare number used to reach `.get()` and crash every reader."""
    return [m for m in map(_record,journal_lines(p)) if m is not None]

def journal_head(mb,s,role):
    """A role's highest written seq. The journal can be ahead of `latest`: a
    crash between the append and the `latest` write leaves it so (M-7)."""
    last=readj(mb.latest(s,role)); p=mb.journal(s,role); head=journal_records(p)[-1:] if p.exists() else []
    return max([int(last.get("seq",0)) if last else 0]+[int(x.get("seq",0)) for x in head])

def invalidate(mb,s):
    """Void review standing. Every participant's verdict floor becomes the head
    of its journal, which `latest` trails after a crash (M-7). A schema-2
    session also advances its review epoch: a verdict is appended outside the
    state lock, so one written against the session as it was before this call
    can still land above the floor, and only its stamp tells it apart."""
    s["verdict_floor"]={r:journal_head(mb,s,r) for r in participants(s)}
    if schema(s)==2: s["review_epoch"]=review_epoch(s)+1

def review_epoch(s): return int(s.get("review_epoch",0))

def other_epoch(s,m,epoch=None):
    """Whether message m was written under another review epoch than `epoch`
    (the session's, by default). A message without the stamp is not judged."""
    return "review_epoch" in m and m["review_epoch"]!=(review_epoch(s) if epoch is None else epoch)

def journal_invalid(p):
    """The line numbers of the invalid lines, so damage is reported rather than
    skipped in silence. The empty string after a final newline is not a line."""
    lines=journal_lines(p)
    if lines and lines[-1]=="": lines=lines[:-1]
    return [n for n,line in enumerate(lines,1) if _record(line) is None]

def seal_torn_tail(p):
    """Before an append: if the journal does not end in a newline, end it.

    A crash mid-append leaves a partial last line. Appending straight after it
    fused the next record onto the fragment, and both were then skipped as one
    unparseable line, so the new message vanished. Sealing turns the fragment
    into its own invalid line, which readers skip and `status` reports. Called
    under the role lock, like the append itself."""
    try:
        with open(p,"rb") as f:
            f.seek(0,os.SEEK_END)
            if f.tell()==0: return
            f.seek(-1,os.SEEK_END)
            if f.read(1)==b"\n": return
    except FileNotFoundError: return
    with open(p,"ab") as f: f.write(b"\n"); f.flush(); os.fsync(f.fileno())

def find_msg(mb,s,msg_id):
    """The message `<role>:<seq>` in this session, or None."""
    m=re.fullmatch(r"([a-z][a-z0-9-]*):([1-9][0-9]*)",msg_id or "")
    if not m or m.group(1) not in journal_roles(s): return None
    p=mb.journal(s,m.group(1))
    if not p.exists(): return None
    for x in journal_records(p):
        if int(x.get("seq",0))==int(m.group(2)): return x
    return None

def visible(m,role):
    """Mail a role may see and refer to: its own, addressed to it, or broadcast."""
    return m.get("role")==role or role in (m.get("to") or []) or bool(m.get("broadcast"))

def _check_recipients(s,role,named):
    """Every resolved recipient list, explicit or inferred, obeys the same rules."""
    sb=authority(s)["standby"]
    for x in named:
        if x not in participants(s): raise SystemExit(f"unknown recipient {x!r} (participants: {', '.join(participants(s))})")
        if x==role: raise SystemExit("a participant cannot address itself")
        if x in sb: raise SystemExit(f"STANDBY_NO_MAIL {x} is on standby: it receives no mail until it holds the reviewer seat")
    if len(set(named))!=len(named): raise SystemExit("--to names a recipient twice")

FORWARD_TTL=2   # forward edges a request may take from its author

def waiting_map(s):
    """Schema 2's waits: {msg_id: {from, kind, since, pending[], answered_by[]}}.

    A schema-2 pair written before the map held one scalar record; it is read
    as the equivalent single entry rather than dropped."""
    w=s.get("waiting")
    if not w: return {}
    if "from_role" in w:
        mid=f"{w['from_role']}:{w['seq']}"
        return {mid:{"from":w["from_role"],"kind":w.get("kind"),"since":w.get("since"),
                     "pending":[w.get("for_role")],"answered_by":[]}}
    return w

def unread_for(mb,s,role):
    """[(sender, first, last)] of mail addressed to `role` it has not consumed.

    "Consumed" is the reader's own per-sender cursor (acknowledged under ack
    delivery), so mail an unattended reader printed still counts. Read-only:
    it is what a wake adapter asks before waking the agent."""
    if schema(s)==1:
        peer=the_peer(s,role); seen=int((readj(mb.cursor(s,role),{}) or {}).get("peer_seq",0))
        seqs=[int(m["seq"]) for m in journal_after(mb,s,peer,seen)]
        return [(peer,min(seqs),max(seqs))] if seqs else []
    c=v2_cursor(s,role,readj(mb.cursor(s,role),{}) or {}); out=[]
    for snd in [r for r in participants(s) if r!=role]:
        seqs=[int(m["seq"]) for m in journal_after(mb,s,snd,int(c["from"][snd].get("peer_seq",0))) if visible(m,role) and seat_gate(s,m,role)=="deliver"]
        if seqs: out.append((snd,min(seqs),max(seqs)))
    return out

def address(mb,s,role,kind,expect,to,reply_to,broadcast,internal=False,forward=False):
    """Recipients and lineage for a post, validated on snapshot `s`.

    Schema 1 is the historic pair and keeps its implicit peer; directed-mail
    flags are refused there rather than silently ignored. Schema 2 resolves
    `to[]` from the flags, and returns the fields the message will carry."""
    if schema(s)==1:
        if to or reply_to or broadcast or forward:
            raise SystemExit("--to, --reply-to and --broadcast need an N-party session (start it with --with)")
        the_peer(s,role)
        return {}
    others=[r for r in participants(s) if r!=role and r not in authority(s)["standby"]]
    if broadcast and forward:
        raise SystemExit("--forward and --broadcast are exclusive: a forward goes to named recipients")
    if broadcast:
        # A broadcast is a new notice, never part of a thread: a threaded
        # escalation is directed to the thread's origin instead.
        if reply_to: raise SystemExit("--broadcast and --reply-to are exclusive; a threaded ESCALATE goes to the thread origin")
        if not internal and kind not in BROADCAST_KINDS:
            raise SystemExit(f"--broadcast is allowed only for {', '.join(sorted(BROADCAST_KINDS))}; "
                             f"{kind} notices come from their own commands")
        if expect: raise SystemExit("--broadcast cannot --expect-reply: a notice must not create a wait")
        if to: raise SystemExit("--broadcast and --to are exclusive")
        return {"to":others,"broadcast":True,"reply_to":reply_to,"route_trace":[role],"ttl":None,"thread_id":None}
    named=[x.strip() for x in (to or "").split(",") if x.strip()]
    if forward:
        # A forward carries a request on to someone else. It must name who, and
        # it must reference mail the forwarder actually received. Its route may
        # not revisit anyone already on it, and it spends one edge of the ttl.
        if not reply_to: raise SystemExit("--forward needs --reply-to <msg_id> (the message being forwarded)")
        if not named: raise SystemExit("--forward needs --to (who the request goes to next)")
        mref=find_msg(mb,s,reply_to)
        if not mref or not visible(mref,role):
            raise SystemExit(f"--reply-to {reply_to}: no such message visible to {role} in this session")
        _check_recipients(s,role,named)
        route=list(mref.get("route_trace") or [mref["role"]])
        # The forwarder must be receiving this request for the first time. An
        # author re-sending its own request, or anyone passing a reply back down
        # the route it already travelled, would duplicate itself on the route.
        if role in route:
            raise SystemExit(f"{role} is already on this request's route ({' -> '.join(route)}); "
                             f"forward only a request you received. Reply instead, or ESCALATE to the thread origin")
        trace=route+[role]
        ttl=mref.get("ttl"); ttl=FORWARD_TTL if ttl is None else int(ttl)
        if ttl<=0: raise SystemExit(f"{reply_to} may not be forwarded again (ttl exhausted); reply to it, or ESCALATE to the thread origin")
        loop=[x for x in named if x in trace]
        if loop: raise SystemExit(f"{', '.join(loop)} already on this request's route ({' -> '.join(trace)}); "
                                  f"a forward cannot loop. Reply instead, or ESCALATE to the thread origin")
        return {"to":named,"broadcast":False,"reply_to":reply_to,"thread_id":mref.get("thread_id") or reply_to,
                "route_trace":trace,"ttl":ttl-1,"forward":True}
    _check_recipients(s,role,named)
    if reply_to:
        mref=find_msg(mb,s,reply_to)
        if not mref or not visible(mref,role):
            raise SystemExit(f"--reply-to {reply_to}: no such message visible to {role} in this session")
        author=mref["role"]
        if kind=="ESCALATE" and not named:
            origin=(mref.get("thread_id") or reply_to).split(":")[0]
            named=[origin] if origin!=role else [author]
        if not named: named=[author]
        if kind!="ESCALATE" and named!=[author]:
            raise SystemExit(f"a reply goes to the author of {reply_to} ({author}); reaching anyone else is a forward")
        if author==role and kind!="ESCALATE": raise SystemExit("a reply to your own message has no recipient")
        _check_recipients(s,role,named)          # again, now that defaults are resolved
        return {"to":named,"broadcast":False,"reply_to":reply_to,"thread_id":mref.get("thread_id") or reply_to,
                "route_trace":list(mref.get("route_trace") or [author]),"ttl":mref.get("ttl")}
    if not named:
        if len(others)!=1: raise SystemExit(f"--to is required with {len(participants(s))} participants")
        named=others
    _check_recipients(s,role,named)
    return {"to":named,"broadcast":False,"reply_to":None,"thread_id":None,"route_trace":[role],"ttl":None}

def the_peer(s,role):
    """The one other participant of a two-participant session.

    Every path that still assumes exactly one peer goes through here, so a
    three-party session reaching it stops loudly instead of silently reading
    one of two peers. A two-participant session of any identities (including
    localpilot) resolves correctly."""
    ps=[r for r in participants(s) if r!=role]
    if len(ps)!=1:
        raise SystemExit(f"not supported for three-party sessions yet: this command assumes one peer "
                         f"(participants: {', '.join(participants(s))})")
    return ps[0]

def authority(s):
    """Who owns the current unit, who must agree before it closes, who advises.

    `owner` stays the one writable owner field; this only derives the rest.
    Schema 1 stores nothing: its one peer is the required reviewer, exactly
    the historic rule. Schema 2 freezes the declaration per unit."""
    o=s["owner"]; rec=s.get("authority") or {}
    adv=list(rec.get("advisers") or []); sb=list(rec.get("standby") or [])
    req=rec.get("required_reviewers")
    if req is None: req=[r for r in participants(s) if r!=o and r not in adv and r not in sb]
    return {"owner":o,"required_reviewers":list(req),"advisers":adv,"standby":sb}

def declare_authority(parts,owner,advisers,standby=None):
    """Validate an --advisers declaration and return the record to freeze.

    Every non-owner participant not named as an adviser is a required
    reviewer. A declaration that leaves nobody required is refused: a unit
    nobody must agree to could be closed on the owner's word alone."""
    named=[x.strip() for x in (advisers or "").split(",") if x.strip() and x.strip()!="none"]
    if len(set(named))!=len(named): raise SystemExit("--advisers names a participant twice")
    for x in named:
        if x not in parts: raise SystemExit(f"adviser {x} is not a participant (participants: {', '.join(parts)})")
        if x==owner: raise SystemExit(f"adviser {x} is the owner; the owner cannot advise on its own unit")
    sb=[x.strip() for x in (standby or "").split(",") if x.strip()]
    if len(parts)>3 and not sb: raise SystemExit(f"a session has 2 or 3 participants, not {len(parts)}; four need --standby with two standbys")
    if sb:
        if named: raise SystemExit("--standby and --advisers are exclusive: a standby-seat session has one reviewer seat and its standbys")
        if len(set(sb))!=len(sb): raise SystemExit("--standby names a participant twice")
        for x in sb:
            if x not in parts: raise SystemExit(f"standby {x} is not a participant (participants: {', '.join(parts)})")
            if x==owner: raise SystemExit(f"standby {x} is the owner; only a reviewer can stand by")
        pool=[x for x in parts if x!=owner]
        if len(parts)<3: raise SystemExit("--standby needs three or four participants: the owner, the seat holder and one or two standbys")
        if len(sb)!=len(pool)-1: raise SystemExit(f"--standby must name every non-owner participant except the seat holder ({len(pool)-1} of {', '.join(pool)})")
        if [x for x in pool if x in sb]!=sb: raise SystemExit(f"--standby must list the standbys in participant order ({', '.join(x for x in pool if x in sb)})")
        if any(host_of(x) not in SEAT_HOSTS for x in pool):
            raise SystemExit(f"--standby is for reviewer accounts that read their own quota: every non-owner participant must be a {' or '.join(SEAT_HOSTS)} participant")
    req=[x for x in parts if x!=owner and x not in named and x not in sb]
    if not req: raise SystemExit("--advisers leaves no required reviewer; at least one non-owner participant must be required to agree")
    rec={"required_reviewers":req,"advisers":[x for x in parts if x in named]}
    if sb: rec["standby"]=sb
    return rec

def pool_beyond_1_6(rec):
    """Whether a standby declaration needs the 1.7 pool rules: more than one
    standby, or a seat account that is not Codex. A 1.6 build would read only
    the first standby, or apply Codex-only rules, so such a session requires
    `standby-pool` (spec T-6)."""
    sb=rec.get("standby") or []
    return len(sb)>1 or any(host_of(x)!="codex" for x in rec["required_reviewers"]+sb)

def handoff_authority(s,new_owner):
    """The reviewer sets after `new_owner` takes the unit over, or a refusal.

    - The incoming owner was a required reviewer: it leaves the set. The old
      owner wrote the work, so it is never the independent reviewer; it
      becomes a required reviewer only when nobody else is left, and an
      adviser otherwise.
    - The incoming owner was an adviser: the required reviewers are unchanged
      and the old owner takes the adviser slot.

    Nobody who is a required reviewer stops being one, except by becoming the
    owner, and the result is never an empty required set."""
    a=authority(s); old=s["owner"]; order=participants(s)
    req=[r for r in a["required_reviewers"] if r!=new_owner]; adv=[r for r in a["advisers"] if r!=new_owner]
    if new_owner in a["required_reviewers"] and not req: req.append(old)
    else: adv.append(old)
    if not req: raise SystemExit("this handoff would leave no required reviewer; refusing")
    return {"required_reviewers":[r for r in order if r in req],"advisers":[r for r in order if r in adv]}

def pauses(s):
    """Every recorded quota pause, by participant.

    Schema 1 keeps its single `pause` record, so an older build reads the same
    file it always did. Schema 2 keeps one record per participant, so two
    participants can be rate-limited at once. A schema-2 session written before
    the per-participant map existed still holds a single `pause`; it is read
    as a one-entry map, so a blocking pause from that build never vanishes."""
    if schema(s)==2 and "pauses" in s: return dict(s.get("pauses") or {})
    p=s.get("pause"); return {p["role"]:p} if p else {}

def _migrate_pauses(s):
    """Move a schema-2 session's legacy single `pause` into the map, once."""
    if schema(s)==2 and "pauses" not in s:
        s["pauses"]=pauses(s); s.pop("pause",None)

def pause_blocks(s,role):
    """Whether `role`'s pause stops the unit: the owner's or a required reviewer's
    does; an adviser's is informational."""
    a=authority(s); return role==a["owner"] or role in a["required_reviewers"]

def settle_status(s):
    """Derive active/paused from the pauses and the unit's authority.

    The one place the session's paused state is decided. Every write that
    changes a pause, the owner or the reviewer sets calls it, so the status
    can never disagree with who may block: guard-write reads it."""
    if s.get("status") not in ("active","paused"): return s
    s["status"]="paused" if any(pause_blocks(s,r) for r in pauses(s)) else "active"
    return s

def set_pause(s,role,rec):
    _migrate_pauses(s)
    if schema(s)==2: s["pauses"]={**(s.get("pauses") or {}),role:rec}
    else: s["pause"]=rec
    return settle_status(s)

def clear_pause(s,role):
    _migrate_pauses(s)
    if schema(s)==2:
        ps=dict(s.get("pauses") or {}); ps.pop(role,None); s["pauses"]=ps
    elif (s.get("pause") or {}).get("role")==role: s["pause"]=None
    return settle_status(s)

def pause_line(s,role,rec):
    return (f"PAUSE {role} {'blocking' if pause_blocks(s,role) else 'informational'} "
            f"reason={rec.get('reason') or '-'} resume_at={rec.get('resume_at') or '-'}")

def authority_line(owner,rec,label=None):
    return (f"AUTHORITY{' unit='+label if label else ''} owner={owner} required={','.join(rec.get('required_reviewers') or []) or '-'} "
            f"advisers={','.join(rec.get('advisers') or []) or '-'}"+(f" standby={','.join(rec['standby'])}" if rec.get("standby") else ""))
def parse_ts(v):
    if not v: return None
    if v.isdigit(): return float(v)
    return datetime.fromisoformat(v.replace("Z","+00:00")).timestamp()
def fmt_ts(v): return datetime.fromtimestamp(v,timezone.utc).isoformat(timespec="seconds").replace("+00:00","Z") if v else None

def git(repo,*args,check=True):
    # GIT_OPTIONAL_LOCKS=0 stops `git status` refreshing (and rewriting) the index
    # as a side effect. A command that advertises itself as read-only must not
    # touch .git, and `verify-request` makes exactly that claim.
    env={**os.environ,"GIT_OPTIONAL_LOCKS":"0"}
    # Decode as UTF-8, not the locale codepage. Git emits path bytes as stored,
    # and `text=True` alone decodes them with cp1252 on a default Windows install
    # — so a filename with an accent came back mojibake and then "did not exist".
    try:
        p=subprocess.run(["git","-C",str(repo),*args],text=True,encoding="utf-8",errors="replace",
                         stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env)
    except OSError:
        # No git executable at all. Every `check=False` caller is asking "is this
        # a working tree", and for those the honest answer is no. Raising instead
        # would make `--no-vcs` — whose entire purpose is not needing Git — fail
        # on a machine without Git installed.
        if check: raise SystemExit("git is not available on PATH")
        return ""
    if check and p.returncode: raise SystemExit(p.stderr.strip() or "git failed")
    return p.stdout.rstrip("\n")

def find_mailbox(start):
    """The nearest ancestor holding a mailbox, or None.

    Git mode never needs this — `rev-parse --show-toplevel` answers from any
    subdirectory — but a no-VCS tree has no such oracle, and the two terminals
    still have to agree on one root no matter which directory each was opened
    in. The mailbox is that anchor: `start` creates it once, at the root.

    A `.pair-programming/` with no entries at all is not a mailbox: it holds no
    session and no backend marker, so it neither anchors nor decides the mode.
    A command that waited out a purge can leave one behind (its state lock
    creates the directory again), and read as a Git mailbox it refused every
    later `start --no-vcs` there. One that cannot be listed still anchors, so
    state that cannot be read is refused rather than ignored."""
    p=Path(start).resolve()
    for q in (p,*p.parents):
        d=q/PAIR_DIR
        if not d.is_dir(): continue
        try:
            with os.scandir(d) as entries:
                if next(entries,None) is None: continue
        except OSError: pass
        return q
    return None

def mailbox_vcs(repo):
    """The backend this mailbox was started on: "git" or "none".

    Frozen, for the same reason companions are frozen. A `git init` run later in
    a directory that was deliberately paired without version control must not
    move the review boundary under a session already running on it."""
    m=readj(Path(repo)/PAIR_DIR/VCS_FILE)
    return "none" if isinstance(m,dict) and m.get("vcs")=="none" else "git"


def live_session_at(mb_root):
    """True when this mailbox still holds a session that is not finished with.

    Parked and paused both count: a parked session is resumable work, and a
    paused one is live work whose peer is down. Only `completed` and `abandoned`
    are finished — the same line `purge` draws."""
    # A mailbox whose pointer cannot be resolved is treated as live: the
    # conservative answer, because "live" keeps its anchor rather than letting a
    # later `git init` capture it.
    try: s=MB(Path(mb_root)).active()
    except SystemExit: return True
    return isinstance(s,dict) and s.get("status") not in TERMINAL

def root(path=None,no_vcs=False):
    p=Path(path or os.getcwd()).resolve()
    mb=find_mailbox(p)
    # A no-VCS mailbox outranks live detection *while a session is running in
    # it*, so a `git init` landing mid-session cannot re-anchor a pair whose
    # every pin was taken against the directory. Once that session is completed
    # or abandoned the mailbox is an archive, and an archive must not capture a
    # repository created or cloned underneath it later: that path ran a real
    # repository's session in no-VCS mode, anchored to an ancestor directory
    # nobody named, without saying so. The archive stays reachable through the
    # branches below, where there is no Git to prefer, so `status`, `transcript`
    # and `purge` still find it.
    if mb and mailbox_vcs(mb)=="none" and live_session_at(mb): return mb
    # git's own "fatal: not a git repository" names neither the tool that asked
    # nor why it cares, which is unhelpful when the asker is a skill the user
    # just invoked and the answer is "point it at a working tree".
    top=git(p,"rev-parse","--show-toplevel",check=False)
    if no_vcs:
        if top: raise SystemExit(f"--no-vcs was passed inside the Git working tree at {top}; version control that exists must not be ignored, because the review boundary would silently stop using it. Drop the flag, or run outside the tree")
        # Only a Git mailbox is a conflict. A no-VCS one whose last session is
        # finished is exactly where a new `--no-vcs` session belongs.
        if mb and mailbox_vcs(mb)=="git": raise SystemExit(f"the mailbox at {mb} was started under Git; --no-vcs cannot change the backend of a mailbox that already has one")
        if mb: return mb
        return p
    if top: return Path(top).resolve()
    if mb: return mb
    raise SystemExit(f"pair-programming found no Git repository and no existing mailbox at {p}. Either point it at a working tree, or start the session with `--no-vcs` to anchor ownership to a content digest of this directory instead of Git HEAD")
def retry_sharing_violation(fn):
    """`fn()`, retried while it raises PermissionError: 40 tries 50 ms apart,
    and the last one is raised (spec L-7, L-8). On Windows a replace or read
    that meets another process's open handle fails that way, transiently;
    anything else is not retried. The handler has no OS gate on purpose."""
    for i in range(40):
        try: return fn()
        except PermissionError:
            if i==39: raise
            time.sleep(.05)

def atomic(path,obj):
    path.parent.mkdir(parents=True,exist_ok=True)
    data=json.dumps(obj,ensure_ascii=False,separators=(",",":"))+"\n"
    fd,tmp=tempfile.mkstemp(prefix=path.name+".",suffix=".tmp",dir=path.parent)
    try:
        with os.fdopen(fd,"w",encoding="utf-8",newline="\n") as f:
            f.write(data); f.flush(); os.fsync(f.fileno())
        # Windows refuses a replace while another process has the target open
        # (a reader, or a concurrent replace): a transient sharing violation, not
        # a real permission failure. Retry briefly, then fail as before.
        retry_sharing_violation(lambda: os.replace(tmp,path))
    finally:
        try: os.unlink(tmp)
        except FileNotFoundError: pass
def atomic_text(path,text):
    """`atomic` for a plain-text file (the schema-2 sentinel)."""
    path.parent.mkdir(parents=True,exist_ok=True)
    fd,tmp=tempfile.mkstemp(prefix=path.name+".",suffix=".tmp",dir=path.parent)
    try:
        with os.fdopen(fd,"w",encoding="utf-8",newline="\n") as f:
            f.write(text); f.flush(); os.fsync(f.fileno())
        retry_sharing_violation(lambda: os.replace(tmp,path))
    finally:
        try: os.unlink(tmp)
        except FileNotFoundError: pass

def read_text_retry(path):
    """A file's text, or None if absent, riding out a transient Windows sharing
    violation exactly as `readj` does. The pointer is read raw (the schema-2
    sentinel is not JSON), and a raw read must not be the one place where a
    concurrent `atomic` replace fails the command."""
    try: return retry_sharing_violation(lambda: path.read_text(encoding="utf-8"))
    except FileNotFoundError: return None

def mailbox_rel(path):
    """`path` relative to the mailbox directory when it is inside one, for
    messages that must not depend on where the repository lives."""
    parts=Path(path).parts
    return "/".join(parts[parts.index(PAIR_DIR)+1:]) if PAIR_DIR in parts else str(path)

def readj(path,default=None):
    # Deliberately narrow. Swallowing decode/OS errors here reads a corrupt
    # active session as "no active session", and `start` then overwrites the
    # pointer and orphans live work — a data-loss path dressed as robustness.
    # Tolerance for unreadable state belongs in `scan_sessions`, which decides
    # per caller whether skipping or refusing is correct.
    # The one exception retried: on Windows a read that lands while `atomic`
    # replaces the file fails with a sharing violation. That is transient, and
    # it is still raised if it persists.
    try: text=retry_sharing_violation(lambda: path.read_text(encoding="utf-8"))
    except FileNotFoundError: return default
    try: return json.loads(text)
    except json.JSONDecodeError as e:
        # Still a JSONDecodeError, so callers that decide per case keep
        # working, but one that names the record: an uncaught one used to
        # surface as a bare traceback.
        raise json.JSONDecodeError(f"{mailbox_rel(path)} is not valid JSON ({e.msg})",e.doc,e.pos) from None

# Process identity. A recorded process is its pid plus a start-time token: a
# recycled pid carries another start time. The token formats live here only,
# so every reader of a recorded `pid_started` agrees with every writer.
_PROCESS_QUERY_LIMITED_INFORMATION,_SYNCHRONIZE=0x1000,0x00100000
_WAIT_OBJECT_0,_WAIT_TIMEOUT=0x0,0x102
_ERROR_ACCESS_DENIED,_ERROR_INVALID_PARAMETER=5,87
_KERNEL32=None

def _kernel32():
    """pair.py's own kernel32 with explicit signatures, loaded on first use (Windows only).

    Private, so these signatures never change, or depend on, the instance that
    other code shares through ctypes.windll."""
    global _KERNEL32
    if _KERNEL32 is None:
        import ctypes
        from ctypes import wintypes
        k32=ctypes.WinDLL("kernel32",use_last_error=True)
        k32.OpenProcess.restype=wintypes.HANDLE
        k32.OpenProcess.argtypes=(wintypes.DWORD,wintypes.BOOL,wintypes.DWORD)
        k32.GetProcessTimes.restype=wintypes.BOOL
        k32.GetProcessTimes.argtypes=(wintypes.HANDLE,)+(ctypes.POINTER(wintypes.FILETIME),)*4
        k32.WaitForSingleObject.restype=wintypes.DWORD
        k32.WaitForSingleObject.argtypes=(wintypes.HANDLE,wintypes.DWORD)
        k32.CloseHandle.restype=wintypes.BOOL
        k32.CloseHandle.argtypes=(wintypes.HANDLE,)
        _KERNEL32=k32
    return _KERNEL32

def pid_of(value):
    """`value` as a process id, or None when it is missing or cannot be one.

    Only a positive int below 2**31 qualifies: os.kill reads zero and negative
    values as process groups (-1: every process this user may signal), and a
    larger value overflows it."""
    return value if type(value) is int and 0<value<2**31 else None

def process_exists(pid):
    """Whether process `pid` exists: True, False (proven gone) or None (unknown).

    A probe that fails is never proof that a process ended."""
    pid=pid_of(pid)
    if pid is None: return False
    if os.name=="nt":
        import ctypes
        k32=_kernel32()
        h=k32.OpenProcess(_SYNCHRONIZE,False,pid)
        if not h:
            # Access denied still proves that the process exists; the
            # start-time check decides whose it is.
            return {_ERROR_INVALID_PARAMETER:False,_ERROR_ACCESS_DENIED:True}.get(ctypes.get_last_error())
        try:
            # A handle still opens for a process that has exited but not been
            # reaped, so ask whether the process object is signalled.
            return {_WAIT_TIMEOUT:True,_WAIT_OBJECT_0:False}.get(k32.WaitForSingleObject(h,0))
        finally: k32.CloseHandle(h)
    try: os.kill(pid,0)
    except ProcessLookupError: return False
    except PermissionError: return True
    except OSError: return None
    return True

def handle_start_time(h):
    """The start-time token of the process behind Windows handle `h`, or None.

    process_start_time() reads it here, and so does a caller that already holds
    a handle, so their tokens always agree."""
    import ctypes
    from ctypes import wintypes
    times=[wintypes.FILETIME() for _ in range(4)]
    if not _kernel32().GetProcessTimes(h,*(ctypes.byref(t) for t in times)): return None
    return f"win:{(times[0].dwHighDateTime<<32)|times[0].dwLowDateTime}"

# --- Windows job primitives ---------------------------------------------------
# Shared with pair-conductor.py, which aliases them: one implementation, and the
# conductor keeps depending on this module, never the reverse.
CREATE_SUSPENDED = 0x4
CREATE_NO_WINDOW = 0x08000000
JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000
JOB_EXTENDED_LIMITS = 9
PROCESS_TERMINATE, PROCESS_SET_QUOTA, PROCESS_QUERY_LIMITED_INFORMATION, SYNCHRONIZE = 0x1, 0x100, 0x1000, 0x100000
JOB_PROCESS_ACCESS = PROCESS_SET_QUOTA | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | SYNCHRONIZE
THREAD_SUSPEND_RESUME, THREAD_QUERY_LIMITED_INFORMATION = 0x2, 0x800
TH32CS_SNAPTHREAD = 0x4
ERROR_NO_MORE_FILES = 18
RESUME_FAILED = 0xFFFFFFFF

class ContainmentError(Exception):
    """Containment cannot be set up, or a worker cannot be contained or
    identified. Raised before the worker's program could run; a process created
    for it has been ended."""


@functools.lru_cache(maxsize=None)
def win_structs():
    """The Win32 structures that containment fills (Windows only):
    `(JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, THREADENTRY32)`."""
    import ctypes
    from ctypes import wintypes

    class JOBOBJECT_BASIC_LIMIT_INFORMATION(ctypes.Structure):
        _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64),
                    ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", ctypes.c_size_t),
                    ("MaximumWorkingSetSize", ctypes.c_size_t), ("ActiveProcessLimit", wintypes.DWORD),
                    ("Affinity", ctypes.c_size_t), ("PriorityClass", wintypes.DWORD),
                    ("SchedulingClass", wintypes.DWORD)]

    class IO_COUNTERS(ctypes.Structure):
        _fields_ = [(name, ctypes.c_uint64) for name in ("ReadOperationCount", "WriteOperationCount",
                                                         "OtherOperationCount", "ReadTransferCount",
                                                         "WriteTransferCount", "OtherTransferCount")]

    class JOBOBJECT_EXTENDED_LIMIT_INFORMATION(ctypes.Structure):
        _fields_ = [("BasicLimitInformation", JOBOBJECT_BASIC_LIMIT_INFORMATION), ("IoInfo", IO_COUNTERS),
                    ("ProcessMemoryLimit", ctypes.c_size_t), ("JobMemoryLimit", ctypes.c_size_t),
                    ("PeakProcessMemoryUsed", ctypes.c_size_t), ("PeakJobMemoryUsed", ctypes.c_size_t)]

    class JOBOBJECT_BASIC_ACCOUNTING_INFORMATION(ctypes.Structure):
        _fields_ = [("TotalUserTime", ctypes.c_int64), ("TotalKernelTime", ctypes.c_int64),
                    ("ThisPeriodTotalUserTime", ctypes.c_int64), ("ThisPeriodTotalKernelTime", ctypes.c_int64),
                    ("TotalPageFaultCount", wintypes.DWORD), ("TotalProcesses", wintypes.DWORD),
                    ("ActiveProcesses", wintypes.DWORD), ("TotalTerminatedProcesses", wintypes.DWORD)]

    class THREADENTRY32(ctypes.Structure):
        _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD), ("th32ThreadID", wintypes.DWORD),
                    ("th32OwnerProcessID", wintypes.DWORD), ("tpBasePri", wintypes.LONG),
                    ("tpDeltaPri", wintypes.LONG), ("dwFlags", wintypes.DWORD)]

    return JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, THREADENTRY32


@functools.lru_cache(maxsize=None)
def kernel32():
    """This module's own kernel32, with explicit signatures (Windows only).

    Private, so these signatures never change, or depend on, the instance that
    other code shares through ctypes.windll."""
    import ctypes
    from ctypes import wintypes
    handle, dword, ok = wintypes.HANDLE, wintypes.DWORD, wintypes.BOOL
    entry = ctypes.POINTER(win_structs()[2])
    k32 = ctypes.WinDLL("kernel32", use_last_error=True)
    for name, restype, argtypes in (
            ("CreateJobObjectW", handle, (wintypes.LPVOID, wintypes.LPCWSTR)),
            ("SetInformationJobObject", ok, (handle, ctypes.c_int, wintypes.LPVOID, dword)),
            ("QueryInformationJobObject", ok, (handle, ctypes.c_int, wintypes.LPVOID, dword, wintypes.LPDWORD)),
            ("AssignProcessToJobObject", ok, (handle, handle)),
            ("TerminateJobObject", ok, (handle, wintypes.UINT)),
            ("GetCurrentProcess", handle, ()),
            ("OpenProcess", handle, (dword, ok, dword)),
            ("CloseHandle", ok, (handle,)),
            ("CreateToolhelp32Snapshot", handle, (dword, dword)),
            ("Thread32First", ok, (handle, entry)),
            ("Thread32Next", ok, (handle, entry)),
            ("OpenThread", handle, (dword, ok, dword)),
            ("GetProcessIdOfThread", dword, (handle,)),
            ("ResumeThread", dword, (handle,))):
        function = getattr(k32, name)
        function.restype, function.argtypes = restype, argtypes
    return k32


def win_failure(what):
    """A ContainmentError for the Win32 call `what`, which has just failed.
    Build it before any other call: the next one replaces the error code."""
    import ctypes
    code = ctypes.get_last_error()
    return ContainmentError(f"{what} failed: [WinError {code}] {ctypes.FormatError(code).strip()}")


def close_handles(*handles):
    for h in handles:
        if h:
            kernel32().CloseHandle(h)


def new_job(kill_on_close=True):
    """A new job object. It allows no breakaway, and its handle is not
    inheritable. With `kill_on_close` it ends every process in it when its last
    handle closes; without it, closing the handle leaves them running."""
    import ctypes
    k32 = kernel32()
    job = k32.CreateJobObjectW(None, None)
    if not job:
        raise win_failure("CreateJobObjectW")
    if not kill_on_close:
        return job
    limits = win_structs()[0]()
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    if not k32.SetInformationJobObject(job, JOB_EXTENDED_LIMITS, ctypes.byref(limits), ctypes.sizeof(limits)):
        error = win_failure("SetInformationJobObject")
        close_handles(job)
        raise error
    return job


def assign(job, process):
    """Put the process behind handle `process` into `job`."""
    if not kernel32().AssignProcessToJobObject(job, process):
        raise win_failure("AssignProcessToJobObject")


def only_thread(pid):
    """The id of the one thread of process `pid`. Refused when no snapshot can
    list the threads, or when the process has any other number of them."""
    import ctypes
    k32 = kernel32()
    snapshot = k32.CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)
    if not snapshot or snapshot == ctypes.c_void_p(-1).value:
        raise win_failure("CreateToolhelp32Snapshot")
    try:
        entry = win_structs()[2]()
        entry.dwSize = ctypes.sizeof(entry)
        threads = []
        more = k32.Thread32First(snapshot, ctypes.byref(entry))
        while more:
            if entry.th32OwnerProcessID == pid:
                threads.append(entry.th32ThreadID)
            more = k32.Thread32Next(snapshot, ctypes.byref(entry))
        if ctypes.get_last_error() != ERROR_NO_MORE_FILES:
            raise win_failure("Thread32Next")
    finally:
        close_handles(snapshot)
    if len(threads) != 1:
        raise ContainmentError(f"process {pid} has {len(threads)} threads before it is resumed, not 1")
    return threads[0]


def resume_suspended(pid):
    """Resume the one thread of process `pid`, created suspended: it must still
    belong to `pid` and have been suspended exactly once."""
    k32 = kernel32()
    tid = only_thread(pid)
    h = k32.OpenThread(THREAD_SUSPEND_RESUME | THREAD_QUERY_LIMITED_INFORMATION, False, tid)
    if not h:
        raise win_failure(f"OpenThread({tid})")
    try:
        if k32.GetProcessIdOfThread(h) != pid:
            raise ContainmentError(f"thread {tid} cannot be proven to belong to process {pid}")
        previous = k32.ResumeThread(h)
        if previous == RESUME_FAILED:
            raise win_failure(f"ResumeThread({tid})")
        if previous != 1:
            raise ContainmentError(f"thread {tid} of process {pid} was suspended {previous} times, not once")
    finally:
        close_handles(h)


def process_start_time(pid):
    """A start-time token for process `pid`, or None when it cannot be read.

    Together with the pid it names one process: a recycled pid carries a
    different start time. None means unknown, and unknown never matches: it
    is never proof that a process ended."""
    try:
        pid=int(pid)
        if os.name=="nt":
            k32=_kernel32()
            h=k32.OpenProcess(_PROCESS_QUERY_LIMITED_INFORMATION,False,pid)
            if not h: return None
            try: return handle_start_time(h)
            finally: k32.CloseHandle(h)
        stat_file=Path(f"/proc/{pid}/stat")
        if stat_file.exists():
            # The command name is parenthesised and may contain spaces, so
            # count fields after the last ")": field 22, starttime, is index 19.
            fields=stat_file.read_text(encoding="utf-8",errors="replace").rsplit(")",1)[1].split()
            boot=Path("/proc/sys/kernel/random/boot_id").read_text(encoding="utf-8").strip()
            return f"linux:{boot}:{fields[19]}"
        r=subprocess.run(["ps","-o","lstart=","-p",str(pid)],capture_output=True,text=True,
                         timeout=10,env=dict(os.environ,LC_ALL="C"))
        return f"ps:{r.stdout.strip()}" if r.returncode==0 and r.stdout.strip() else None
    except (OSError,ValueError,IndexError,subprocess.TimeoutExpired):
        return None

def exclude_path(repo):
    """The lexical path to info/exclude — deliberately not `.resolve()`d.

    Resolving erases symlink identity: if the file is a link, the resolved path
    names its target and every later `reparse` check answers about the target
    instead. Joining without resolving keeps the link visible so it can be
    refused."""
    p=Path(git(repo,"rev-parse","--git-path","info/exclude"))
    return p if p.is_absolute() else (repo/p)

def exclude(repo,mode=None):
    """Ignore the mailbox, and record that we were the one who said so.

    The marker is a plain comment line, which Git honours and ignores, sitting
    directly above the rule. It goes here rather than inside the mailbox for two
    reasons: a record in `.pair-programming/` would count toward "is the container
    empty" when the purge asks, and it would vanish exactly when the mailbox is
    removed - which is the moment the answer is needed.

    In no-VCS mode there is nothing tracking this directory, so there is nothing
    to tell to ignore the mailbox, and no info/exclude to write to. The mode is
    passed in rather than read back from the mailbox: `start` calls this before
    the marker exists, and a default of "git" would then write an ignore rule
    into a repository the user is not in."""
    if (mode or mailbox_vcs(repo))=="none": return
    p=exclude_path(repo)
    rule="/"+PAIR_DIR+"/"
    try:
        p.parent.mkdir(parents=True,exist_ok=True)
        cur=p.read_text(encoding="utf-8",errors="replace") if p.exists() else ""
        if rule in cur.splitlines(): return
        # If the file had no final newline we must add one to start our block,
        # and removing the block then has to put the file back exactly as it
        # was. A note on the marker records that we supplied that separator;
        # without it, purge left behind a trailing newline the user never wrote
        # and the byte-preservation promise was quietly false.
        needs_sep=bool(cur) and not cur.endswith(("\n","\r"))
        with p.open("a",encoding="utf-8",newline="\n") as f:
            if needs_sep: f.write("\n")
            f.write((EXCLUDE_MARK+NO_EOL_NOTE if needs_sep else EXCLUDE_MARK)+"\n"+rule+"\n")
    except OSError as e:
        # A host sandbox that keeps .git read-only refuses exactly this write,
        # and a bare traceback named neither the file nor a way forward.
        raise SystemExit(f"cannot write {p} ({e.strerror or type(e).__name__}). start adds the line {rule} there so Git "
                         "ignores the mailbox. The host most likely keeps .git read-only: approve this command once, "
                         f"or add the line {rule} to that file by hand, then run start again") from None

def glob_re(pat):
    """A glob over `/`-separated path segments, as a regex.

    `fnmatch` is not usable here: its `*` matches `/` too, so `plans/*` would
    authorize `plans/a/b/c` and the allowlist would be wider than it reads.
    `**` spans segments; `*` and `?` never cross one."""
    out=["(?s:"]; i=0; n=len(pat)
    while i<n:
        c=pat[i]
        if c=="*":
            if pat[i:i+3]=="**/": out.append("(?:[^/]+/)*"); i+=3; continue
            if pat[i:i+2]=="**": out.append(".*"); i+=2; continue
            out.append("[^/]*"); i+=1; continue
        if c=="?": out.append("[^/]"); i+=1; continue
        if c=="[":
            j=i+1
            if j<n and pat[j] in "!^": j+=1
            if j<n and pat[j]=="]": j+=1
            while j<n and pat[j]!="]": j+=1
            if j>=n: out.append(re.escape(c)); i+=1; continue
            inner=pat[i+1:j]
            out.append("["+("^"+inner[1:] if inner[:1] in ("!","^") else inner)+"]"); i=j+1; continue
        out.append(re.escape(c)); i+=1
    out.append(r")\Z")
    return re.compile("".join(out))

def glob_match(pats,rel):
    """True when `rel` — POSIX form, relative to the companion root — is allowed.

    Matching is case-sensitive on every platform. A case-insensitive filesystem
    can therefore refuse a write whose glob differs only in case: the safe
    direction, and a deterministic one. A protocol rule that meant different
    things on Windows and Linux would be worse than one that sometimes says no."""
    return any(glob_re(g).match(rel) for g in pats)

def pairignore(repo):
    """Paths excluded from the no-VCS scan, declared explicitly or not at all.

    There is deliberately no built-in deny list — no node_modules, no dist, no
    .venv. Guessing a project's build directories drops files from the review
    set silently, and silent exclusion is the one thing the review protocol
    forbids. What the scan does instead is report its own size, so a directory
    nobody meant to sweep shows up on the first command rather than at review."""
    p=Path(repo)/PAIRIGNORE
    if not p.exists(): return []
    return [t for t in (l.strip() for l in p.read_text(encoding="utf-8",errors="replace").splitlines())
            if t and not t.startswith("#")]

WILD=("*","?","[")

def prune_pats(pats):
    """Directory forms of the ignore globs, so a big subtree is never walked.

    Pruning a directory is only equivalent to filtering its contents when the
    pattern covers the *whole* subtree, so only patterns that do are turned into
    prunes: `build/**`, `build/`, and a literal path like `build` or `build/out`
    with no wildcard in it. A wildcard pattern is never a prune — `foo/*` names
    the direct children of `foo` and must not cross a segment, yet as a prune it
    matched the directory `foo/bar` and took `foo/bar/deep.txt` with it. That is
    the widening this function existed to avoid, committed by the function
    itself."""
    out=set()
    for g in pats:
        if g.endswith("/**"): out.add(g[:-3].rstrip("/")); continue
        if g.endswith("/"): out.add(g.rstrip("/")); continue
        if not any(w in g for w in WILD): out.add(g)
    return sorted(x for x in out if x)

def scan_tree(repo,pats=None):
    """Content manifest of a directory: one sorted row per file and per link.

    Rows are `(relpath, kind, size, sha256)`. The hash is over file bytes, so
    the digest this feeds is content-derived — stat metadata cannot authorize a
    boundary, because a same-size rewrite can preserve or restore an mtime and
    the next owner would then accept bytes nobody offered.

    Links — POSIX symlinks, Windows junctions, mount points — are recorded and
    never followed, and never descended into. Git supplied that containment for
    free: it stores a symlink as a blob holding its target text and never walks
    through one. A plain recursive walk would pull whatever the link points at
    into the session's review boundary from outside its root. A link's row
    hashes the target text, not the target's bytes, and carries kind `l`, so a
    link named X can never produce the same row as a regular file named X.

    **Every I/O error is fatal here.** Listing, stat, read and readlink failures
    all abort the scan by name. Tolerating them was worse than it looked: an
    unreadable directory dropped its entire subtree from the manifest, and an
    unreadable file got a fixed placeholder digest — so the failure state was
    *stable*, the digest before and after matched, and `handoff-accept` would
    authorize a transfer over bytes nothing had hashed while the documentation
    said the digest was content-derived. A boundary that cannot be computed has
    to say so. The way past a file that genuinely cannot be read is to exclude it
    in `.pairignore`, deliberately and where both roles can see it."""
    pats=pairignore(repo) if pats is None else pats
    prunes=prune_pats(pats)
    rows=[]
    def fail(what,rel,err):
        raise SystemExit(f"cannot {what} {rel!r} under {repo}: {err}\n"
                         f"  the content digest covers every file, so a path it cannot read leaves the boundary undefined;\n"
                         f"  fix the permission, or exclude the path in {PAIRIGNORE} where both roles can see it")
    def walk(d,base):
        try: entries=sorted(os.scandir(d),key=lambda e:e.name)
        except OSError as err: fail("list",base or ".",err)
        for e in entries:
            rel=f"{base}/{e.name}" if base else e.name
            # The mailbox is session state, not work under review, and `.git`
            # would be swept at any depth by a nested repository.
            if (not base and e.name==PAIR_DIR) or e.name==".git": continue
            if reparse(Path(e.path)):
                try: tgt=os.readlink(e.path)
                except OSError as err: fail("read the link at",rel,err)
                rows.append((rel,"l",-1,hashlib.sha256(tgt.encode("utf-8","surrogatepass")).hexdigest())); continue
            try: isdir=e.is_dir(follow_symlinks=False)
            except OSError as err: fail("stat",rel,err)
            if isdir:
                if not glob_match(prunes,rel): walk(e.path,rel)
                continue
            if pats and glob_match(pats,rel): continue
            try: rows.append((rel,"f",e.stat(follow_symlinks=False).st_size,
                              hashlib.sha256(Path(e.path).read_bytes()).hexdigest()))
            except OSError as err: fail("read",rel,err)
    walk(Path(repo),"")
    rows.sort()
    return rows

def manifest_blob(rows):
    r"""Manifest rows as bytes: four NUL-terminated fields per row, nothing else.

    NUL is the only separator, and rows are not newline-delimited, because NUL is
    the only byte a POSIX filename cannot contain. A newline can: `a\nb` is a
    legal name, and framing rows by newline turned one such file into two
    malformed halves that the reader then dropped — hiding the path from the
    changed set and from the digest that authorizes a handoff. Parsing is
    therefore positional, in groups of four, with no delimiter to disagree
    about."""
    return b"".join(f.encode("utf-8","surrogatepass")+b"\0" for r,k,s,d in rows for f in (r,k,str(s),d))

def tree_digest(rows): return "T:"+hashlib.sha256(manifest_blob(rows)).hexdigest()[:12]

def write_manifest(path,rows):
    path.parent.mkdir(parents=True,exist_ok=True)
    fd,tmp=tempfile.mkstemp(prefix=path.name+".",suffix=".tmp",dir=path.parent)
    try:
        with os.fdopen(fd,"wb") as f: f.write(manifest_blob(rows)); f.flush(); os.fsync(f.fileno())
        os.replace(tmp,path)
    finally:
        try: os.unlink(tmp)
        except FileNotFoundError: pass

def read_manifest(path):
    """`{relpath: (kind, size, sha256)}`, or None when there is no manifest.

    None and empty are different answers and callers rely on the difference: an
    empty manifest means the base was an empty directory, while a missing one
    means the base is unknown and the changed set has to fall back to the whole
    tree rather than to nothing.

    A manifest that is present but damaged is neither, and is refused. Skipping
    a bad record would drop a path from the base, and a path missing from the
    base compares equal to nothing — so the file would silently leave the review
    set. Loud is correct here: the fallback for an unreadable base is to rebuild
    it, which the operator can only do if told."""
    try: raw=Path(path).read_bytes()
    except (FileNotFoundError,NotADirectoryError): return None
    fields=raw.split(b"\0")
    # One trailing empty element from the final terminator, and nothing after it.
    if fields and fields[-1]==b"": fields.pop()
    if len(fields)%4: raise SystemExit(f"manifest {path} is truncated ({len(fields)} fields is not a whole number of 4-field records); the unit base cannot be trusted, so re-open the unit rather than reviewing against it")
    out={}
    for i in range(0,len(fields),4):
        rel,kind,size,dg=(f.decode("utf-8","surrogatepass") for f in fields[i:i+4])
        if rel in out: raise SystemExit(f"manifest {path} lists {rel!r} twice; the unit base is ambiguous and cannot be reviewed against")
        out[rel]=(kind,size,dg)
    return out

# A companion allowlist that matches the whole tree is not an allowlist. It turns
# the sibling into a second workspace — exactly what "read widely, write narrowly"
# exists to prevent — and it would be invisible in review, because every stray
# write would look declared.
CATCH_ALL={"**","*","**/*","./**","/**"}

def companion_root(repo,spec):
    """Resolve one declared companion to its own root, and to its own backend.

    The backend is detected per companion rather than inherited from the anchor:
    a project may well keep code in a Git repository and plan records in a plain
    directory, or the reverse, and forcing them to match would refuse a real
    layout for no safety gain. Detection is safe here in a way it is not for the
    anchor — the path is written out in `.pair-companion.json`, so there is no
    "the user was one directory above their repo" mistake to protect against."""
    q=Path(spec)
    q=(q if q.is_absolute() else (repo/q)).resolve()
    if not q.is_dir(): raise SystemExit(f"companion repository {spec!r} does not exist at {q}")
    top=git(q,"rev-parse","--show-toplevel",check=False)
    if not top: return q,"none"
    top=Path(top).resolve()
    if top!=q: raise SystemExit(f"companion repository {spec!r} points inside a working tree rather than at its root; name {top} instead")
    return top,"git"

LOCAL_BINDINGS="companions.local.json"

def load_bindings(repo):
    """This machine's paths for declared companions: `{name: path}`, or {}.

    Lives inside the mailbox directory, which is already excluded from version
    control, so a clone never inherits another machine's layout."""
    p=repo/PAIR_DIR/LOCAL_BINDINGS
    if not p.exists(): return {}
    where=f"{PAIR_DIR}/{LOCAL_BINDINGS}"
    try: cfg=json.loads(p.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e: raise SystemExit(f"{where} is not valid JSON: {e}")
    b=cfg.get("bindings") if isinstance(cfg,dict) else None
    if not isinstance(b,dict) or not all(isinstance(k,str) and isinstance(v,str) and v.strip() for k,v in b.items()):
        raise SystemExit(f'{where} must be an object with a "bindings" map of companion name to path')
    return {k.strip():v for k,v in b.items()}

def load_companions(repo):
    """The active companions; see `load_companion_decl` for the absent ones."""
    return load_companion_decl(repo)[0]

def load_companion_decl(repo):
    """Read and validate `.pair-companion.json`: `(active, absent)`.

    Declared once per anchor repository and tracked, so the exception is a
    property of the project rather than something renegotiated every session, and
    so a human reading the repository can see it too.

    An entry marked `"optional": true` may be missing on this machine. Its path
    comes from the local binding for its name, else from its tracked `"repo"`.
    When neither resolves to a directory it is returned in `absent` with a
    reason, instead of failing the start: the review boundary is still declared
    in the repository, it just has nothing on this machine to cover. A required
    entry that is missing fails exactly as before."""
    p=repo/COMPANION_FILE; bindings=load_bindings(repo)
    if not p.exists():
        if bindings: raise SystemExit(f"{PAIR_DIR}/{LOCAL_BINDINGS} binds {', '.join(sorted(bindings))} but {COMPANION_FILE} declares no companions; a binding cannot widen the boundary")
        return [],[]
    try: cfg=json.loads(p.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e: raise SystemExit(f"{COMPANION_FILE} is not valid JSON: {e}")
    if not isinstance(cfg,dict) or not isinstance(cfg.get("companions"),list):
        raise SystemExit(f'{COMPANION_FILE} must be an object with a "companions" list')
    out=[]; absent=[]; names={}; roots={}; declared=set()
    for i,c in enumerate(cfg["companions"]):
        where=f"{COMPANION_FILE} companions[{i}]"
        if not isinstance(c,dict): raise SystemExit(f"{where} must be an object")
        spec=c.get("repo"); pats=c.get("write"); why=(c.get("why") or "").strip() if isinstance(c.get("why"),str) else ""
        if "optional" in c and not isinstance(c["optional"],bool): raise SystemExit(f'{where} "optional" must be true or false')
        optional=c.get("optional") is True
        explicit=(c.get("name") or "").strip() if isinstance(c.get("name"),str) else ""
        if optional and not explicit: raise SystemExit(f'{where} is optional and needs an explicit "name"; the machine-local binding is keyed by it')
        if spec is not None and (not isinstance(spec,str) or not spec.strip()): raise SystemExit(f'{where} "repo" must be a non-empty path')
        if not optional and spec is None: raise SystemExit(f'{where} needs a "repo" path')
        if not isinstance(pats,list) or not pats or not all(isinstance(g,str) and g.strip() for g in pats):
            raise SystemExit(f'{where} needs a non-empty "write" list of path globs; an undeclared write scope is not a companion, it is a second workspace')
        # Required, and not ceremony: this string is what `status` and the
        # verification request show when a reader asks why the boundary is wider
        # than one working tree.
        if not why: raise SystemExit(f'{where} needs a "why"; the reason travels with the declaration into status and the review request')
        for g in pats:
            g2=g.strip()
            if g2 in CATCH_ALL: raise SystemExit(f"{where} glob {g!r} matches the whole companion tree; declare the record paths this session actually writes")
            if g2.startswith("/") or "\\" in g2 or (len(g2)>1 and g2[1]==":"):
                raise SystemExit(f"{where} glob {g!r} must be a relative POSIX-style pattern: forward slashes, no drive letter, no leading /")
            if ".." in PurePosixPath(g2).parts: raise SystemExit(f"{where} glob {g!r} may not escape the companion root with '..'")
        key=explicit or Path(spec).name
        # Checked before the absent branch below: two entries sharing a key make
        # both the binding and the frozen boundary ambiguous, whether each one is
        # present on this machine or not.
        if key in declared: raise SystemExit(f'{where} reuses the companion name {key!r}; give each entry a distinct "name"')
        declared.add(key)
        spec=bindings.get(key) or spec
        if optional:
            q=None if not spec else Path(spec)
            q=None if q is None else (q if q.is_absolute() else (repo/q)).resolve()
            if q is None or not q.is_dir():
                absent.append({"name":key,"reason":"unbound" if q is None else "missing","write":[g.strip() for g in pats],"why":why})
                continue
        top,cvcs=companion_root(repo,spec)
        if top==repo: raise SystemExit(f"{where} names the session's own working tree; a companion is a different repository")
        if top in repo.parents or repo in top.parents:
            raise SystemExit(f"{where} ({top}) is nested with the session tree {repo}; ownership of a shared path would be undefined")
        name=((c.get("name") or "").strip() if isinstance(c.get("name"),str) else "") or top.name
        if name in names: raise SystemExit(f'{where} reuses the companion name {name!r} (already {names[name]}); give one an explicit "name"')
        if str(top) in roots: raise SystemExit(f'{where} declares {top} twice; merge the two "write" lists')
        names[name]=str(top); roots[str(top)]=name
        # `mkey` is frozen here and never recomputed from the name, so the file a
        # companion's base manifest lives in cannot collide with the anchor's or
        # with another companion's.
        out.append({"name":name,"spec":spec,"root":str(top),"vcs":cvcs,"mkey":f"c{len(out)}","write":[g.strip() for g in pats],"why":why})
    stray=sorted(set(bindings)-declared)
    if stray: raise SystemExit(f"{PAIR_DIR}/{LOCAL_BINDINGS} binds undeclared companion(s) {', '.join(stray)}; declare them in {COMPANION_FILE} first: a binding cannot widen the boundary")
    return out,absent

def ckey(c,i):
    """A companion's frozen manifest key, or its position for one frozen before
    `mkey` existed. Position is the same value `load_companions` would have
    assigned, and the list order never changes within a session."""
    return c.get("mkey") or f"c{i}"

def companion_of(s,path):
    """The declared companion containing `path`, and the path relative to it.

    Reads the session's frozen list, never the config file. The declaration is
    resolved once at `start` and snapshotted there, so editing
    `.pair-companion.json` mid-session cannot widen what the peer is reviewing
    under them — the same reason `base_head` is a snapshot and not a live read."""
    q=Path(path).resolve()
    for c in (s.get("companions") or []):
        r=Path(c["root"])
        if q==r or r in q.parents: return c,q.relative_to(r).as_posix()
    return None,None

def snap_companions(comps,rows_out=None):
    """Base `HEAD`/status per companion, as `snap` records for the anchor tree.

    `rows_out`, when a dict is passed, receives each no-VCS companion's manifest
    rows keyed by index, so the caller writes that companion's base manifest from
    the very rows its digest was taken over rather than from a second scan."""
    out=[]
    for i,c in enumerate(comps):
        q,rows=snap_rows(Path(c["root"]),c.get("vcs"))
        if rows is not None and rows_out is not None: rows_out[i]=rows
        out.append({**c,**q})
    return out

def absent_line(c):
    return f"COMPANION_ABSENT name={c['name']} reason={c['reason']} write={','.join(c['write'])} why={c['why']}"

def companion_line(c):
    # The backend is printed, not merely stored: it tells the reader which of the
    # two boundary definitions applies to this tree — a commit range, or a
    # content digest with no history behind it.
    return (f"COMPANION {c['name']} root={c['root']} vcs={c.get('vcs') or 'git'} "
            f"write={','.join(c['write'])} why={c['why']}")

def vcs_lines(repo,s,count=None):
    """What `start` and `join` both print when the session has no version control.

    Printed rather than left in session.json, for the reason the COMPANION lines
    are: the peer's `join` prints the identical block, so both terminals learn
    the boundary — which root, how many files are in it, and what was excluded —
    without either having to be told in prose. The file count is here so that a
    directory nobody meant to sweep is visible on the first command instead of at
    review, and the ignore list is here because an exclusion that is not named is
    exactly the silent one the protocol forbids."""
    if (s.get("vcs") or mailbox_vcs(repo))!="none": return []
    pats=pairignore(repo)
    # `count` comes from the caller when it has already scanned. Re-scanning just
    # to print a number would content-hash the whole tree a second time, and
    # would also report a count taken at a different instant from the digest on
    # the line beside it.
    if count is None: count=len(scan_tree(repo,pats))
    return [f"VCS none root={repo} files={count} base={s.get('base_head')}",
            "  ownership is anchored to a sha256 content digest of this directory, not to Git HEAD;",
            "  there is no history, so the review set is a manifest delta against the unit base",
            "  ignore: "+(", ".join(pats) if pats else f"(none; add {PAIRIGNORE} to exclude paths)")]

# State and role locks this process holds, by path.
HELD=set()

class Gone(SystemExit):
    """A `Lock(make=False)` whose directory is gone: the session, or the whole
    mailbox, that it guards was purged. Its exit text is SESSION_CLOSED."""

class Lock:
    """An exclusive lock file (spec L-5).

    `make=False` never creates the lock's directory; a missing one raises Gone.
    A writer that had waited out a `purge` and then created that directory for
    its lock rebuilt what the purge removed: the session directory, for a role
    lock, or the mailbox itself, for the state lock."""
    def __init__(self,p,wait=10,make=True): self.p=p; self.fd=None; self.wait=wait; self.make=make
    def _own(self,fd):
        """Whether the lock path still names the file open as `fd`."""
        try: return os.path.samestat(os.fstat(fd),os.stat(self.p))
        except FileNotFoundError: return False
    def _reap(self):
        """Remove the lock file if it is orphaned (L-5): True when removed.

        Age alone never decides. On POSIX the holder keeps an flock on the
        file, which the kernel drops when the process dies; a reaper that is
        refused the flock has met a live holder. Once granted, the age and the
        path are read again under it: the file may be a successor's, created
        since the deadline, or already replaced by another reaper. On Windows
        the holder's open handle refuses the delete itself."""
        if fcntl is None:
            if time.time()-self.p.stat().st_mtime<=60: return False
            try: self.p.unlink(); return True
            except PermissionError: return False
        # A lock file that cannot be opened cannot be shown to be orphaned.
        try: fd=os.open(self.p,os.O_RDWR)
        except PermissionError: return False
        try:
            try: fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB)
            except BlockingIOError: return False
            if time.time()-os.fstat(fd).st_mtime<=60 or not self._own(fd): return False
            self.p.unlink(); return True
        finally: os.close(fd)
    def __enter__(self):
        end=time.monotonic()+self.wait; reaped=False
        if self.make: self.p.parent.mkdir(parents=True,exist_ok=True)
        while True:
            try:
                fd=os.open(self.p,os.O_CREAT|os.O_EXCL|os.O_WRONLY)
                if fcntl is not None:
                    # Not a blocking flock: a reaper that inspects the new file
                    # holds its flock for a moment, and one that stalls there
                    # must not hold this writer past its deadline.
                    while True:
                        try: fcntl.flock(fd,fcntl.LOCK_EX|fcntl.LOCK_NB); break
                        except OSError as e:
                            if isinstance(e,BlockingIOError) and time.monotonic()<end: time.sleep(.05); continue
                            # The file stays: whoever holds its flock may remove
                            # it and let a successor take the path at any moment,
                            # so no check here could make a delete safe. It is
                            # an orphan for the ordinary reaping to find.
                            os.close(fd)
                            raise SystemExit("mailbox lock busy" if isinstance(e,BlockingIOError) else
                                             f"mailbox lock: this filesystem refuses flock ({e.strerror or e})") from None
                    # A reaper may have removed the file between its creation
                    # and the flock; the flock then covers an unlinked file.
                    if not self._own(fd): os.close(fd); continue
                os.write(fd,f"{os.getpid()} {now()}\n".encode()); self.fd=fd; HELD.add(self.p); return self
            except FileNotFoundError:
                if self.make: raise
                raise Gone("SESSION_CLOSED") from None
            # PermissionError is the same condition on Windows: re-creating a lock
            # file another process has just unlinked, while its delete is still
            # pending, is refused with "access denied" rather than "exists".
            # Treating it as fatal crashed concurrent posts under load.
            except (FileExistsError,PermissionError):
                t=time.monotonic()
                if t>=end:
                    # Past the deadline every path ends, bounded. A stale holder
                    # is reaped once; a lock released right at the deadline gets
                    # one short grace. A PermissionError that persists with no
                    # lock file to inspect (an unwritable directory) must fail
                    # rather than retry forever.
                    try:
                        if not reaped and self._reap(): reaped=True; continue
                    except FileNotFoundError:
                        if t<end+1: time.sleep(.05); continue
                    raise SystemExit("mailbox lock busy")
                time.sleep(.05)
    def __exit__(self,*_):
        HELD.discard(self.p)
        if fcntl is None:
            # Windows cannot delete the file while its handle is open, so the
            # handle goes first. A reaper may remove the closed file and a
            # successor take the path before the delete below: the delete is
            # then refused, and the path names another file. That is a
            # released lock. The same file still refusing is a real failure.
            mine=None
            if self.fd is not None: mine=os.fstat(self.fd); os.close(self.fd)
            for i in range(40):
                try: self.p.unlink(); return
                except FileNotFoundError: return
                except PermissionError:
                    try: same=mine is None or os.path.samestat(mine,os.stat(self.p))
                    except FileNotFoundError: return
                    if not same: return
                    if i==39: raise
                    time.sleep(.05)
        # Unlinked before the flock is dropped, and only while the path is
        # still this lock's file: a build that reaps by age alone may have
        # removed it, and the path would then name a successor's lock.
        if self.fd is None: return
        try:
            if self._own(self.fd): self.p.unlink()
        except FileNotFoundError: pass
        finally: os.close(self.fd)

UNPINNED=object()   # MB.post: no unit pin (a unit_id of None is still a pin)

class MB:
    def __init__(self,repo): self.repo=repo; self.base=repo/PAIR_DIR; self.lock=self.base/".state.lock"
    def pointer(self):
        """The active pointer as a dict, or None. Understands the schema-2 sentinel.

        A sentinel with no schema-2 pointer is the state a crash between the two
        close steps leaves. If the session it names is finished or parked, the
        slot is free; anything else is corruption, and it is refused rather than
        guessed at."""
        try: return self._pointer()
        except SystemExit:
            if self.lock in HELD: raise
        # The files of a pointer are written one after the other under the
        # state lock (S-7), and are read here one after the other: a writer
        # between two of its writes, or a whole park and start between two of
        # these reads, looks the same as corruption. Only a reading made while
        # this process holds the lock is refused.
        try:
            with Lock(self.lock,make=False): return self._pointer()
        except Gone: return self._pointer()
    def _pointer(self):
        p=self.base/ACTIVE_V1
        raw=read_text_retry(p)
        if raw is None: return None
        if raw.startswith(SENTINEL_PREFIX):
            # The sentinel names its session. The v2 pointer is trusted only when
            # it names the same one: a stale pointer left by an earlier session
            # must never redirect this one while an older build is blocked by a
            # sentinel naming another.
            sid=raw[len(SENTINEL_PREFIX):].split(":",1)[0].strip()
            a=readj(self.base/ACTIVE_V2)
            if isinstance(a,dict) and a.get("session_id"):
                if a["session_id"]==sid: return {**a,"schema":2}
                raise SystemExit(f"corrupt mailbox: {ACTIVE_V1} marks N-party session {sid} but {ACTIVE_V2} "
                                 f"names {a['session_id']}; refusing to guess which is live")
            d=self.base/"sessions"/sid
            t=readj(d/SESSION_V2) if re.fullmatch(r"[0-9A-Za-z-]+",sid or "") else None
            if isinstance(t,dict) and t.get("status") in (TERMINAL|{"parked"}): return None
            # Judged only under the state lock: without it this is also what a
            # `start` between its two writes looks like.
            if self.lock in HELD and never_opened(d,t): return None
            raise SystemExit(f"corrupt mailbox: {ACTIVE_V1} marks an N-party session ({sid or 'unknown'}) "
                             f"but {ACTIVE_V2} is missing and that session is not closed or parked")
        a=readj(p)
        return {**a,"schema":1} if isinstance(a,dict) else a
    def active(self):
        a=self.pointer()
        if not a: return None
        rec=readj(session_file(self.base/"sessions"/a["session_id"],want=a.get("schema")))
        # A live pointer whose session record is missing is corruption, not
        # "no session": reading it as absent let `start` publish a new session
        # over the pointer and orphan the one it named (spec L-8).
        if rec is None:
            raise SystemExit(f"corrupt mailbox: the pointer names session {a['session_id']}, but its record is missing; "
                             "refusing to guess. Restore the record, or remove the pointer if that session is gone")
        return check_session(rec,f"session {a['session_id']}",a.get("schema"))
    def point(self,s,status=None):
        """Make `s` the session the mailbox points at.

        Schema 2 writes the sentinel FIRST, then its own pointer: a crash between
        them leaves an older build already blocked, never a free-looking slot."""
        meta={"session_id":s["session_id"],"driver":s["driver"],"status":status or s["status"],"updated_at":now()}
        if schema(s)==1:
            atomic(self.base/ACTIVE_V1,meta); self._retire_v2_pointer(); return
        meta["participants"]=participants(s); meta["schema"]=2
        atomic_text(self.base/ACTIVE_V1,f"{SENTINEL_PREFIX}{s['session_id']}: this mailbox needs a pair-programming "
                    f"build that supports N-party sessions. See {ACTIVE_V2}.\n")
        atomic(self.base/ACTIVE_V2,meta)
    def unpoint(self,s):
        """Release the slot a schema-2 session held: its pointer first, then the
        sentinel, and only a sentinel that names this session. A crash between
        leaves the sentinel, which `pointer` resolves as free once `s` is closed
        or parked, while an older build stays blocked."""
        p2=self.base/ACTIVE_V2; a=readj(p2)
        if isinstance(a,dict) and a.get("session_id")==s["session_id"]:
            try: p2.unlink()
            except FileNotFoundError: pass
        p1=self.base/ACTIVE_V1
        raw=read_text_retry(p1)
        if raw is None: return
        if raw.startswith(f"{SENTINEL_PREFIX}{s['session_id']}:"):
            try: p1.unlink()
            except FileNotFoundError: pass
    def sd(self,s): return self.base/"sessions"/s["session_id"]
    def file(self,s,area,role,ext): return self.sd(s)/area/f"{role}.{ext}"
    def _retire_v2_pointer(self):
        """Remove a schema-2 pointer left behind once a schema-1 pointer is live.

        Order matters: the JSON `active.json` is already written, so the mailbox
        resolves as schema 1 whether or not this removal happens. A crash before
        it leaves a stale pointer that `pointer` ignores for a JSON `active.json`,
        and refuses to follow for any later sentinel naming another session."""
        p2=self.base/ACTIVE_V2
        try: p2.unlink()
        except FileNotFoundError: pass
    def save(self,s):
        if schema(s)==1:
            atomic(self.sd(s)/SESSION_V1,s); atomic(self.base/ACTIVE_V1,{"session_id":s["session_id"],"driver":s["driver"],"status":s["status"],"updated_at":s["updated_at"]})
            self._retire_v2_pointer()
            return
        # Schema 2: the session file first, so a crash never leaves a pointer to
        # a status the file does not hold. A session that no longer holds the
        # slot (parked or closed) releases it; one that does keeps it pointed.
        atomic(self.sd(s)/SESSION_V2,s)
        if s.get("status") in ("active","paused"): self.point(s)
        else: self.unpoint(s)
    def health(self,s,role): return self.file(s,"health",role,"json")
    def latest(self,s,role): return self.file(s,"latest",role,"json")
    def journal(self,s,role): return self.file(s,"journal",role,"jsonl")
    def cursor(self,s,role): return self.file(s,"cursor",role,"json")
    # Delivery facts (spec "Delivery facts"). Each file has one writer, under
    # that writer's role lock; none of them ever moves a cursor.
    def endpoint(self,s,role): return self.file(s,"endpoints",role,"json")
    def pushes(self,s,role): return self.file(s,"pushes",role,"jsonl")
    def receipts(self,s,role): return self.file(s,"receipts",role,"jsonl")
    def role_lock(self,s,role): return self.journal(s,role).with_suffix(".lock")
    def writable(self,s,closed_ok=False):
        """Whether `s` may still be written: its own record is on disk and,
        unless `closed_ok`, not terminal. Read by session id, never through the
        pointer, which may name another session by now."""
        rec=readj(session_file(self.sd(s),want=schema(s)))
        return isinstance(rec,dict) and (closed_ok or rec.get("status") not in TERMINAL)
    @contextlib.contextmanager
    def role_locked(self,s,role,closed_ok=False):
        """`role`'s role lock in session `s` (L-6), held only while `s` is writable.

        It never creates a directory, and once held it reads the record again.
        `purge` holds every target's role locks while it deletes and removes the
        record before it lets them go, so a writer that waited one out refuses
        here as SESSION_CLOSED instead of rebuilding the session as an orphan.
        `closed_ok` is for delivery facts: a session closed since its writer
        read it still takes them until it is purged."""
        lk=Lock(self.role_lock(s,role),make=False); lk.__enter__()
        try:
            if not self.writable(s,closed_ok): raise SystemExit("SESSION_CLOSED")
            yield lk
        finally: lk.__exit__()
    def manifest(self,s,key="anchor",unit=None):
        """Where a no-VCS unit's base manifest lives — one file per tree per unit.

        Out of session.json on purpose: a real tree is thousands of rows, and
        session.json is rewritten on every post. Keyed by unit id so `next-unit`
        re-bases without destroying the finished unit's base, which is what a
        later audit of that unit would have to diff against.

        The key is `anchor` or `c<n>` — never a companion's display name. Naming
        the file after the name was not injective twice over: a companion the
        user called `anchor` took the anchor tree's own path, and two distinct
        roots such as `a/b` and `a_b` collapsed onto one file once the name was
        sanitized for the filesystem. Either way `start` wrote one base and a
        later review compared a different tree against it. `c<n>` is the frozen
        index of the companion in the session's own list, so it is injective by
        construction and stays stable for the life of the session."""
        if not re.fullmatch(r"anchor|c\d+",key): raise SystemExit(f"internal: manifest key {key!r} is not `anchor` or `c<n>`")
        return self.sd(s)/"manifests"/f"{key}-{unit or s.get('unit_id') or 'base'}.mf"
    def set_health(self,role,status,reason=None,resume=None,s=None):
        # `s` lets a locked caller pin the session. Re-deriving it here wrote one
        # session's health while the caller went on to mutate another.
        s=s or require(self,role,allow_paused=True); p=self.health(s,role); old=readj(p,{}) or {}
        changed=any((old.get("status")!=status,old.get("reason")!=reason,old.get("resume_at")!=resume))
        obj={"role":role,"status":status,"generation":int(old.get("generation",0))+(1 if changed or not old else 0),"updated_at":now(),"reason":reason,"resume_at":resume}; atomic(p,obj); return obj
    def post(self,role,kind,body,expect=False,expect_sid=None,to=None,reply_to=None,broadcast=False,internal=False,forward=False,extra=None,expect_unit=UNPINNED,seat_epoch=None):
        s=require(self,role,allow_paused=True)
        if expect_sid and s["session_id"]!=expect_sid:
            raise SystemExit(f"session changed under this command (expected {expect_sid}, active {s['session_id']})")
        if expect_unit is not UNPINNED and s.get("unit_id")!=expect_unit:
            raise SystemExit(f"unit changed under this command (expected {expect_unit}, active {s.get('unit_id')})")
        # A seat notice belongs to the transition that left this epoch. A later
        # transition posts its own, and may have moved a recipient off the seat
        # (T-6), so a superseded notice is not posted: None.
        if seat_epoch is not None and s.get("ownership_epoch")!=seat_epoch: return None
        # Checked on THIS snapshot, the one that chooses the journal. A check made
        # by the caller on an earlier read could validate one session and let the
        # append land in a replacement session with different participants.
        if kind not in KINDS: raise SystemExit("invalid kind")
        fields=address(self,s,role,kind,expect,to,reply_to,broadcast,internal,forward)
        if not body.strip(): raise SystemExit("refusing to post an empty message; a body that failed to render is worse than no post, because the peer treats it as a real turn")
        if len(body)>12000: raise SystemExit("message too large; reference a repo artifact instead")
        # The owner's review request carries the bytes it asks about. Computed
        # before the append and published only after it (publish_review).
        trees=review_snapshot(self,s) if (kind=="REVIEW_REQUEST" and snapshot_on(s) and s.get("owner")==role) else None
        if trees is not None: extra={**(extra or {}),"review_snapshot":snapshot_digest(trees)}
        # A post by the role that owns the pause is not a claim that the peer is
        # back — it IS the peer executing, which is the only evidence that ever
        # mattered. The whole PAUSE RECORD is captured, not just its role, so a
        # post begun under one pause cannot clear a newer same-role replacement.
        # A seat account's pause clears only by its own quota reading or its
        # join (T-6): its seat notices are posted while it is paused, and a
        # verdict landing after an out-of-turn move must not mark it healthy.
        entry_pause=None if role in seat_pool(s) else pauses(s).get(role)
        if entry_pause:
            # Persisted BEFORE the append. Reaching this line is already the
            # proof, so a failed append may lose the message but must not leave
            # a pause the evidence has already disproved — which is precisely the
            # stale state this whole change exists to remove.
            # make=False here and below: a mailbox purged since `require` is
            # refused, never re-created for the lock.
            with Lock(self.lock,make=False):
                fresh=self.active()
                if (fresh and fresh["session_id"]==s["session_id"]
                        and pauses(fresh).get(role)==entry_pause):
                    # Session first. It is the authoritative record and the one
                    # that blocks work, so a failure here leaves the pre-recovery
                    # state intact and retryable. Writing health first instead
                    # left health=ready beside a surviving pause — the disproved
                    # pause standing, which is the whole defect.
                    clear_pause(fresh,role); fresh["updated_at"]=now(); self.save(fresh)
                    self.set_health(role,"ready",s=fresh)
        p=self.journal(s,role)
        if not p.parent.is_dir():
            # `start` makes this directory for every session; the protocol does
            # not require that of every implementation. Made only for a record
            # that is still open, under the state lock that `purge` deletes
            # under, and never with parents=True: that is what rebuilt purged
            # sessions as orphans.
            with Lock(self.lock,make=False):
                if not self.writable(s): raise SystemExit("SESSION_CLOSED")
                p.parent.mkdir(exist_ok=True)
        # One writer at a time per role journal. Allocating the sequence and
        # appending outside a lock let two concurrent posts by the same role take
        # the same number, and on Windows interleave their appends into a torn
        # line. Found by a concurrency stress run; a per-role lock, not the
        # state lock, so the peer's posts are never serialised behind this one.
        # Entered before the role lock, so it also covers the lock's release:
        # once the append has landed, even that failing is POSTED_INCOMPLETE.
        # `role_locked` refuses a session closed or purged since `require`
        # (SESSION_CLOSED) before anything is written.
        appended={}
        with appended_guard(appended,"the role lock could not be released"), self.role_locked(s,role):
            # A seat notice is posted once however often it is offered (T-6).
            if seat_epoch is not None and p.exists():
                for old in journal_records(p):
                    if (old.get("kind"),old.get("epoch"),old.get("body"))==(kind,seat_epoch,body.strip()): return old
            # The next seq follows whichever is higher: `latest`, or the journal's
            # own last record. `latest` is written after the append, so a crash
            # between the two left it one behind, and the next post reused the
            # seq, giving two messages one msg_id.
            seq=journal_head(self,s,role)+1
            seal_torn_tail(p)
            m={"seq":seq,"at":now(),"role":role,"kind":kind,"work_unit":s["work_unit"],"unit_id":s.get("unit_id"),"expect_reply":bool(expect),"body":body.strip()}
            # The owner as this message's own snapshot saw it. The append lands
            # outside the session lock, so a message begun before a handoff can
            # arrive after it; the stamp, not the arrival, says whether its
            # author wrote it as the owner.
            if schema(s)==2: m["owner"]=s["owner"]
            # The review epoch of the same reading (see `invalidate`).
            if schema(s)==2 and kind=="VERDICT": m["review_epoch"]=review_epoch(s)
            # The seat epoch it was addressed under, for the seat gate (T-6).
            if standby_on(s): m["epoch"]=s["ownership_epoch"]
            # Each writer states the protocol on its first record, so a reader of one
            # journal alone knows the rules it was written under.
            if seq==1: m["protocol"]=session_protocol(s)
            if fields:
                mid=f"{role}:{seq}"
                m.update({"msg_id":mid,"to":fields["to"],"reply_to":fields["reply_to"],"broadcast":fields["broadcast"],
                          "thread_id":fields["thread_id"] or mid,"route_trace":fields["route_trace"],"ttl":fields["ttl"],
                          "forward":bool(fields.get("forward"))})
            # Optional 1.1 keys, only when set: an older reader ignores them (V-1).
            if extra: m.update({k:v for k,v in extra.items() if v is not None})
            with p.open("a",encoding="utf-8",newline="\n") as f: f.write(journal_record(m)); f.flush(); os.fsync(f.fileno())
            # In the journal now, so owed its wakes even if a later step fails
            # (P-3). Only queued: `push_all` dials once the command holds no lock.
            PUSHES.append((self,s,m))
            mid=m.get("msg_id") or f"{role}:{seq}"
            appended["mid"]=mid
            # The append above is the post's durability point: nothing after
            # it may report a retryable failure (spec M-7).
            with posted_guard(mid,"the latest record could not be written"):
                atomic(self.latest(s,role),m)
        # The role lock is released before the state lock is taken (L-6). A
        # purge that removed the whole mailbox meanwhile left no session to
        # update, so Gone is skipped just as a session that is no longer active.
        with posted_guard(mid,"the session update did not complete"), contextlib.suppress(Gone), Lock(self.lock,wait=after_append_wait(),make=False):
            fresh=self.active()
            if fresh and fresh["session_id"]==s["session_id"]:
                # The inverse drift the session-first ordering can produce:
                # session recovered, health write interrupted. Reconciled from
                # this FRESH read, not the entry snapshot — a rate limit landing
                # after require() would otherwise let a stale "active" reading
                # overwrite the new pause's health while the pause survived.
                if not entry_pause and role not in pauses(fresh):
                    h=readj(self.health(fresh,role),{}) or {}
                    if h.get("status") in ("rate_limited","paused","offline"):
                        self.set_health(role,"ready",s=fresh)
                # `waiting` belongs to the current work unit. This message was
                # stamped under the unit read at entry, and the append happens
                # outside the lock, so a post begun before a boundary can arrive
                # after it — clearing a wait that belongs to the new unit, or
                # installing an expected reply for a unit that is over. Health
                # recovery above is session-level and stays unconditional. A seat
                # move is such a boundary too (T-6).
                if fresh.get("unit_id")==m.get("unit_id") and m.get("epoch",fresh.get("ownership_epoch"))==fresh.get("ownership_epoch"):
                    if schema(fresh)==1:
                        w=fresh.get("waiting")
                        if w and w.get("for_role")==role: fresh["waiting"]=None
                        if expect: fresh["waiting"]={"from_role":role,"for_role":the_peer(fresh,role),"seq":seq,"kind":kind,"since":m["at"]}
                    else:
                        wm=waiting_map(fresh)
                        # Only a real reply answers: a forward delegates, and must
                        # not tell the asker that its recipient has answered.
                        rt=m.get("reply_to")
                        # An escalation is a notice to the thread origin, not an
                        # answer either.
                        if rt in wm and not m.get("forward") and kind!="ESCALATE" and role in wm[rt]["pending"]:
                            wm[rt]["pending"]=[x for x in wm[rt]["pending"] if x!=role]
                            wm[rt]["answered_by"]=wm[rt].get("answered_by",[])+[role]
                            if not wm[rt]["pending"]: del wm[rt]
                        if expect: wm[m["msg_id"]]={"from":role,"kind":kind,"since":m["at"],"pending":list(m["to"]),"answered_by":[]}
                        fresh["waiting"]=wm or None
                    if trees is not None and fresh.get("owner")==role: publish_review(fresh,role,seq,mid,trees)
                fresh["updated_at"]=now(); self.save(fresh)
        return m

# How long a post waits for the state lock after its durable append: past the
# stale-lock age (60 s), so a dead holder's lock is always reaped first.
AFTER_APPEND_WAIT=65

def after_append_wait():
    """The after-append lock bound; PAIR_TEST_AFTER_APPEND_WAIT_S shortens it in tests."""
    try: return float(os.environ.get("PAIR_TEST_AFTER_APPEND_WAIT_S",AFTER_APPEND_WAIT))
    except ValueError: return AFTER_APPEND_WAIT

@contextlib.contextmanager
def posted_guard(mid,what):
    """Turn any failure after a post's durable append into POSTED_INCOMPLETE
    (exit 6): the message stands, and the caller must not post it again. The
    report never contains the retryable "busy" wording."""
    try:
        yield
    except SystemExit as ex:
        if ex.code==6: raise
        posted_incomplete(mid,what,ex)
    except OSError as ex:
        posted_incomplete(mid,what,ex)

@contextlib.contextmanager
def appended_guard(box,what):
    """posted_guard for a block that may fail before or after its append:
    only once `box["mid"]` is set (the append landed) does a failure become
    POSTED_INCOMPLETE. Before that it passes through unchanged."""
    try:
        yield
    except SystemExit as ex:
        if "mid" not in box or ex.code==6: raise
        posted_incomplete(box["mid"],what,ex)
    except OSError as ex:
        if "mid" not in box: raise
        posted_incomplete(box["mid"],what,ex)

def posted_incomplete(mid,what,ex):
    text=str(ex.code if isinstance(ex,SystemExit) else ex)
    cause="the state lock stayed held" if "lock busy" in text else f"{what} ({type(ex).__name__})"
    print(f"POSTED_INCOMPLETE msg_id={mid} cause={cause}: the message is posted; "
          "its bookkeeping did not complete. Do not post it again.",file=sys.stderr)
    raise SystemExit(6)

def require(mb,role,allow_paused=False):
    s=mb.active()
    if not s: raise SystemExit("NO_ACTIVE_SESSION")
    if role not in participants(s):
        raise SystemExit(f"role not in active session (participants: {', '.join(participants(s))})")
    if s["status"] in ("completed","abandoned"): raise SystemExit("SESSION_CLOSED")
    if s["status"]=="parked": raise SystemExit("SESSION_PARKED")
    if s["status"]=="paused" and not allow_paused: raise SystemExit("SESSION_PAUSED")
    return s

def body(a):
    if getattr(a,"body_file",None): return Path(a.body_file).read_text(encoding="utf-8")
    if getattr(a,"body",None) is not None: return a.body
    raise SystemExit("body required")
def slug(s): return (re.sub(r"[^a-z0-9]+","-",s.lower()).strip("-")[:48] or "pair-task")

def start_participants(role,with_):
    """The ordered participant list `start` records: the starter first.

    No `--with` means the historic pair, so today's two-party command lines are
    unchanged. LocalPilot has no historic peer and must name its partners."""
    if not with_:
        if role not in HISTORIC:
            raise SystemExit(f"--role {role} has no default partner; name the other participant(s) with --with")
        return [role,[r for r in HISTORIC if r!=role][0]]
    named=[x.strip() for x in with_.split(",") if x.strip()]
    for name in named:
        try: participant(name)
        except argparse.ArgumentTypeError as exc: raise SystemExit(str(exc))
    if len(set(named))!=len(named): raise SystemExit("--with names a participant twice")
    parts=[role]+[x for x in named if x!=role]
    if len(parts)!=len(named)+1: raise SystemExit("--with must not repeat the starting role")
    if not 2<=len(parts)<=4: raise SystemExit(f"a session has 2 to 4 participants, not {len(parts)}")
    return parts

@contextlib.contextmanager
def container_rollback(base):
    """Remove the mailbox container again when the command that created it
    fails before writing anything into it. A refused `start` (an info/exclude
    the host will not let it write, say) otherwise left an empty
    `.pair-programming/` behind, which the next command finds as a mailbox."""
    made=not os.path.lexists(base)
    try: yield
    except BaseException:
        if made:
            try: base.rmdir()
            except FileNotFoundError: pass
            except OSError as e:
                # Not empty: whatever was written there since stays. Any other
                # failure is named here, and the failure that stopped this
                # command is still the one raised.
                if e.errno not in (errno.ENOTEMPTY,errno.EEXIST):
                    print(f"could not remove the empty {base} this command created ({e.strerror or e}); remove it by hand",file=sys.stderr)
        raise

# --- participant builds ---------------------------------------------------------
#
# Informational, never protocol state: each participant records the skill
# version it runs under sessions/<sid>/builds/<role>.json, so a pair split
# across two installs of different versions is visible at join.

def skill_version():
    """metadata.version of the SKILL.md beside this script's folder, or "unknown"."""
    try: text=(Path(__file__).resolve().parent.parent/"SKILL.md").read_text(encoding="utf-8")
    except OSError: return "unknown"
    m=re.match(r"---\r?\n(.*?)\r?\n---",text,re.S)
    v=re.search(r"^\s+version:\s*\"?([^\"\s]+)\"?\s*$",m.group(1),re.M) if m else None
    return v.group(1) if v else "unknown"

def record_build(mb,s,role):
    """Best effort: an informational record never fails the command that writes it."""
    try:
        p=mb.sd(s)/"builds"/f"{role}.json"; p.parent.mkdir(exist_ok=True)
        atomic(p,{"role":role,"version":skill_version(),"at":now()})
    except OSError: pass

def builds(mb,s):
    out={}
    for r in participants(s):
        try: b=readj(mb.sd(s)/"builds"/f"{r}.json",{}) or {}
        except (ValueError,OSError): continue  # informational: damage never stops a command
        if isinstance(b,dict) and isinstance(b.get("version"),str): out[r]=b["version"]
    return out

def version_key(v):
    return tuple(int(x) for x in v.split(".")) if re.fullmatch(r"\d+(\.\d+){0,3}",v or "") else None

def build_mismatch(bs):
    """A BUILD_MISMATCH line when the recorded builds differ, else None. It
    names an older install only when every version is comparable."""
    if len(set(bs.values()))<2: return None
    pairs=" ".join(f"{r}={v}" for r,v in sorted(bs.items()))
    keys={r:version_key(v) for r,v in bs.items()}
    if any(k is None for k in keys.values()):
        return f"BUILD_MISMATCH {pairs} (a build reports no comparable version; check each install)"
    new=max(keys.values()); old=sorted(r for r,k in keys.items() if k!=new)
    return f"BUILD_MISMATCH {pairs} (update {','.join(old)} to {'.'.join(map(str,new))}; host-notes, installs)"

def start(a):
    host_name_check(a)
    repo=root(a.repo,no_vcs=getattr(a,"no_vcs",False)); mb=MB(repo); task=body(a).strip()
    # An existing mailbox's recorded backend wins over the flag: `root` has
    # already refused the two ways they could genuinely disagree, so what is left
    # is a second `start` in a directory whose mode was settled by the first.
    vcs="none" if (getattr(a,"no_vcs",False) or ((repo/PAIR_DIR).is_dir() and mailbox_vcs(repo)=="none")) else "git"
    # Outside the lock: reading the declaration touches no mailbox state, and a
    # malformed one should fail without having taken a lock other terminals wait on.
    comps,absent=load_companion_decl(repo)
    parts=start_participants(a.role,getattr(a,"with_",None))
    auth=declare_authority(parts,a.role,getattr(a,"advisers",None),getattr(a,"standby",None))
    # Strict unless asked otherwise. Legacy is an explicit choice for a peer on
    # an older build, never a fallback this command takes on its own.
    pol=getattr(a,"signoff",None) or "strict"
    if getattr(a,"allow_waiter_off",False):
        if getattr(a,"wake",None)!="native": raise SystemExit("--allow-waiter-off needs --wake native")
        if pol!="strict": raise SystemExit("--allow-waiter-off needs a strict session; it is refused with --signoff legacy")
    if pol not in SIGNOFFS: raise SystemExit(f"--signoff must be one of {', '.join(SIGNOFFS)}")
    if getattr(a,"standby",None) and pol!="strict": raise SystemExit("--standby needs a strict session; it is refused with --signoff legacy")
    if getattr(a,"standby",None) and getattr(a,"wake",None)=="native":
        raise SystemExit("--standby is refused with --wake native: a seat account is woken only by its own notifier, which reads its quota first")
    want,decline=bool(getattr(a,"review_snapshot",False)),bool(getattr(a,"no_review_snapshot",False))
    if want and decline:
        raise SystemExit("--review-snapshot and --no-review-snapshot contradict each other; pass one")
    if want and pol!="strict":
        raise SystemExit("--review-snapshot needs strict sign-off; a --signoff legacy session cannot enforce it")
    # On unless declined, where every participant's host is known to implement
    # it. A native participant's build may not, so LocalPilot stays opt-in.
    snap=want or (not decline and pol=="strict" and all(host_of(r) in SNAPSHOT_DEFAULT_HOSTS for r in parts))
    with container_rollback(mb.base), Lock(mb.lock):
        # Inside the lock. Outside it, `start` could read info/exclude, see the
        # rule and skip, while a concurrent `purge` removed that same rule under
        # the lock - leaving a live mailbox that is no longer ignored.
        exclude(repo,vcs)
        old=mb.active()
        if old and old["status"] not in ("completed","abandoned","parked"):
            print(f"ACTIVE session={old['session_id']} driver={old['driver']} status={old['status']} work={old['work_unit']}"); return 3
        sid=datetime.now(timezone.utc).strftime("%Y%m%dT%H%M%SZ")+"-"+uuid.uuid4().hex[:8]
        # Before anything reads it back. `mailbox_vcs` is the authority every
        # later command consults, including the peer's very first `join`.
        atomic(mb.base/VCS_FILE,{"vcs":vcs,"recorded_at":now()})
        # One scan per tree, anchor and companions alike: `q`/`rows` and
        # `crows` are what both the digests and the stored manifests come from.
        q,rows=snap_rows(repo,vcs); crows={}
        s={"session_id":sid,"task":task,"work_unit":a.work_unit or slug(task),"unit_id":"1-"+uuid.uuid4().hex[:8],"driver":a.role,"navigator":parts[1],"owner":a.role,"ownership_epoch":1,"status":"active","phase":"huddle","waiting":None,"pause":None,"handoff":None,"vcs":vcs,"base_head":q["head"],"base_status":q["status"],"companions":snap_companions(comps,crows),"absent_companions":absent,"caps":{a.role:list(CAPS)},"delivery":"print","protocol":PROTOCOL,"signoff":pol,"created_at":now(),"updated_at":now()}
        # Required, so a versioned build without M-6a refuses the session
        # rather than closing it on a prefix AGREE (V-3).
        if pol=="strict": s["requires"]=["strict-signoff"]
        if getattr(a,"context_summaries",False): s["context_summaries"]=True
        # A strict session is schema 2 even for the historic pair: the sentinel
        # is what stops a build from before schema 2, which reads no
        # `requires`, from operating it at all (V-4).
        if pol=="strict" or set(parts)!=set(HISTORIC):
            # Schema 2 carries its participant list and no single navigator: with
            # three identities there is none, and a derived one would be a guess.
            s.pop("navigator"); s.pop("pause"); s["schema"]=2; s["participants"]=parts; s["authority"]=auth; s["pauses"]={}
        # Required on the session, so a build that knows only bare host names
        # refuses an instance-named session before it reads a single record.
        if any(r not in PARTICIPANTS for r in parts): s["requires"]=sorted(set(s.get("requires") or [])|{"participant-instances"})
        if snap: s["requires"]=sorted(set(s.get("requires") or [])|{SNAPSHOT})
        # Optional (V-5): an older reader operates the session with mailbox wake only.
        if getattr(a,"wake",None)=="native": s["wake"]={"requested":"native"}
        # Required (V-8): a reader without waiter policies must refuse a session
        # in which a participant may run with no waiter.
        if getattr(a,"allow_waiter_off",False): s["requires"]=sorted(set(s.get("requires") or [])|{WAITER_OFF})
        # Required (V-8): a reader without the seat rules would deliver mail to
        # the standby and let a paused account's post clear its own pause.
        if getattr(a,"standby",None):
            s["requires"]=sorted(set(s.get("requires") or [])|{STANDBY}|({POOL} if pool_beyond_1_6(auth) else set()))
        # Required: an older build's participant pattern cannot read an agy
        # participant's message ids, so it must refuse the session outright.
        if any(host_of(r)=="agy" for r in parts): s["requires"]=sorted(set(s.get("requires") or [])|{HOST_AGY})
        s["protocol"]=session_protocol(s)
        for area in ("journal","latest","health","cursor"): (mb.sd(s)/area).mkdir(parents=True,exist_ok=True)
        if rows is not None: write_manifest(mb.manifest(s),rows)
        # Not gated on the anchor's mode: a Git anchor may declare a no-VCS
        # companion, and that companion still needs a base to be reviewed
        # against. Gating it left `changed_paths` with no manifest there, falling
        # back to the whole tree on every request.
        for i,r in crows.items(): write_manifest(mb.manifest(s,ckey(s["companions"][i],i)),r)
        mb.save(s)
        record_build(mb,s,a.role)
        for r in participants(s):
            atomic(mb.health(s,r),{"role":r,"status":"ready" if r==a.role else "not_joined","generation":1,"updated_at":now(),"reason":None,"resume_at":None})
            atomic(mb.cursor(s,r),v2_cursor(s,r,{}) if schema(s)==2 else {"peer_seq":0,"peer_health_generation":0,"resume_seen":None,"stale_wait_seq":None})
    others=[r for r in participants(s) if r!=a.role]
    # Two participants keep the historic line exactly; three name every peer.
    print(f"STARTED session={sid} role=driver peer={others[0]} work={s['work_unit']}" if len(others)==1 else
          f"STARTED session={sid} role=driver peers={','.join(others)} work={s['work_unit']}")
    if snapshot_on(s): print("REVIEW_SNAPSHOT on")
    if hasattr(a,"anchor_source"): print(anchor_line(a))
    for line in vcs_lines(repo,s,None if rows is None else len(rows)): print(line)
    # Printed rather than left in session.json: the navigator's `join` prints the
    # same lines, so both terminals learn the widened boundary without either
    # having to be told about it in prose.
    for c in s["companions"]: print(companion_line(c))
    for c in s["absent_companions"]: print(absent_line(c))
    notifier_hint(repo,a.role,sid)
    bind_native(mb,s,a.role,getattr(a,"host_name",None))
    return 0

def notifier_hint(repo,role,sid):
    """One stderr line when a Codex terminal has no notifier bound to this session.

    Only inside Codex (CODEX_THREAD_ID set) and only for a codex role: without a
    notifier, mail that arrives after a Codex turn ends waits for a human, and
    the foreground wait that replaces it costs a model call per tool yield.
    Reads the notifier's state file and nothing else; it never starts one.
    The hint runs after start/join has committed, so a missing, damaged or
    non-object file reads as no live notifier and never fails the command."""
    if not (role=="codex" or role.startswith("codex-")) or not os.environ.get("CODEX_THREAD_ID"): return
    p=Path(repo)/PAIR_DIR/"notifier"/f"{role}.json"
    st=read_obj(p) or {}
    if notifier_proc_live(st,sid,os.environ["CODEX_THREAD_ID"]):
        return  # the recorded process, still running: its pid and start time both match
    print(f"NOTIFIER_HINT no live notifier wakes this Codex thread for {role}: run codex-notifier.py start --repo \"{repo}\" --role {role} "
          "(codex-notifier.py check verifies one; host-notes, Codex notifier)",file=sys.stderr)

def agy_quota_hint(s,role):
    """One stderr line reminding an agy seat-pool account to run its quota reader.

    Only inside agy (ANTIGRAVITY_AGENT set): the reader is agy's own background
    task, and its exit is what wakes agy when the seat comes to it or its quota
    is back. Off stdout, which the protocol pins."""
    if host_of(role)!="agy" or not os.environ.get("ANTIGRAVITY_AGENT") or not standby_on(s) or role not in seat_pool(s): return
    print(f"AGY_QUOTA_HINT role={role}: keep agy-quota.py --role {role} running as a background task beside your watch; "
          "its exit wakes you when the seat comes to you or your quota is back (host-notes, Antigravity CLI)",file=sys.stderr)

def join(a):
    host_name_check(a)
    repo=root(a.repo); mb=MB(repo); end=None if a.timeout==0 else time.monotonic()+a.timeout
    while True:
        owed_notices(mb)
        s=mb.active()
        if s and s["status"]=="parked": raise SystemExit(f"SESSION_PARKED session={s['session_id']} work={s['work_unit']}; use `resume` to bring it back")
        if s and s["status"] not in ("completed","abandoned"):
            # Announce a real transition into ready — a first join, or a return
            # from a quota pause — but stay silent when an already-ready peer
            # merely re-invokes the skill. Every HELLO is a message the driver
            # has to read past.
            # Read the session, record readiness and unpause it under one lock,
            # and carry that session forward. Doing these separately let a
            # park+start land between them, so readiness and the unpause could
            # describe the replacement while the printed task came from the one
            # this join actually resolved.
            with Lock(mb.lock):
                s=mb.active()
                if not s or s["status"] in ("completed","abandoned","parked"): continue
                # Before any write: a refused join must leave the mailbox exactly
                # as it found it (no health file, no capability, no save).
                if a.role not in participants(s):
                    raise SystemExit(f"role not in active session (participants: {', '.join(participants(s))})")
                was=(readj(mb.health(s,a.role),{}) or {}).get("status")
                # Session first, for the same reason as post: it is the record
                # that blocks work, so an interruption leaves the pre-recovery
                # state whole instead of health=ready beside a surviving pause.
                seat,notes=None,[]
                if a.role in pauses(s):
                    clear_pause(s,a.role); seat,notes=seat_after_recovery(mb,s,a.role)
                    stage_notices(s,notes); settle_status(s); s["updated_at"]=now(); mb.save(s)
                # Advertise, and upgrade to acknowledged delivery only when both
                # roles have. Under this lock and before the HELLO below, so the
                # first message the pair exchanges is already delivered under
                # the mode both ends will honour. A session whose starter never
                # advertised stays on print delivery for its whole life.
                caps=s.setdefault("caps",{}); changed=caps.get(a.role)!=CAPS
                caps[a.role]=list(CAPS)
                if delivery(s)=="print" and all("ack" in (caps.get(r) or []) for r in participants(s)):
                    s["delivery"]="ack"; changed=True
                if changed: s["updated_at"]=now(); mb.save(s)
                mb.set_health(a.role,"ready",s=s)
                record_build(mb,s,a.role)
                if not seat:
                    seat,notes=seat_claim(mb,s,a.role)
                    if seat: stage_notices(s,notes); settle_status(s); s["updated_at"]=now(); mb.save(s)
            # Its own binding, before the HELLO below, so that message's wake
            # stands for the resync a new binding owes (N-5a).
            bind_native(mb,s,a.role,getattr(a,"host_name",None))
            native_inputs(mb,s,a.role,getattr(a,"wake_inputs",None),getattr(a,"waiter",None))
            # post takes the lock itself, so it happens outside — pinned to the
            # session id resolved above rather than to whatever is current.
            post_notices(mb,s,notes)
            standby=schema(s)==2 and a.role in authority(s)["standby"]
            if a.role!=s["driver"] and was!="ready" and not standby:
                mb.post(a.role,"HELLO","joined; navigator ready",expect_sid=s["session_id"],
                        broadcast=schema(s)==2,internal=True)
            # The lock is released by now, so re-confirm before announcing a task.
            # This covers the ready/no-HELLO path too, which posts nothing and
            # would otherwise print a task that is no longer the active one.
            cur=mb.active()
            if not cur or cur["session_id"]!=s["session_id"]: continue
            peers=[r for r in participants(s) if r!=a.role]
            rl='driver' if a.role==s['driver'] else 'navigator'
            print(f"JOINED session={s['session_id']} role={rl} peer={peers[0]} work={s['work_unit']}" if len(peers)==1 else
                  f"JOINED session={s['session_id']} role={rl} peers={','.join(peers)} work={s['work_unit']}")
            if seat: print(seat)
            if standby: print(f"STANDBY role={a.role} seat={authority(s)['required_reviewers'][0]}: you receive no mail and need no waiter until you hold the reviewer seat")
            if hasattr(a,"anchor_source"): print(anchor_line(a))
            for line in vcs_lines(repo,s): print(line)
            # Before the task, not after. A navigator that learns the review
            # boundary only by finding the config file may never find it, and a
            # companion nobody reviews is the failure this exists to prevent.
            for c in (s.get("companions") or []): print(companion_line(c))
            for c in (s.get("absent_companions") or []): print(absent_line(c))
            mm=build_mismatch(builds(mb,s))
            if mm: print(mm,file=sys.stderr)
            notifier_hint(repo,a.role,s["session_id"])
            agy_quota_hint(s,a.role)
            print(f"TASK:\n{s['task']}"); return 0
        if end is not None and time.monotonic()>=end: return 1
        time.sleep(a.poll)

def unread(mb,s,role,c):
    p=mb.journal(s,the_peer(s,role)); after=int(c.get("peer_seq",0)); out=[]
    if p.exists():
        out=[m for m in journal_records(p) if int(m.get("seq",0))>after]
    return out

def delivery(s):
    """`ack` or `print`. A session predating negotiation has no field: print."""
    return s.get("delivery") or "print"

def parse_ack(s,role,through):
    """`{sender: seq}` from an --through / --ack-through value.

    A bare number names the one other participant, so it is accepted only when
    there is exactly one. `sender:N[,sender:N]` names each sender explicitly; a
    sender given twice, an unknown sender, or the reader itself is refused."""
    others=[r for r in participants(s) if r!=role]
    t=str(through).strip()
    if re.fullmatch(r"[1-9][0-9]*",t):
        if len(others)!=1:
            raise SystemExit(f"a bare --through names one sender; with {len(participants(s))} participants "
                             f"write sender:N[,sender:N] (senders: {', '.join(others)})")
        return {others[0]:int(t)}
    if schema(s)==1: raise SystemExit("sender:N acknowledgement needs an N-party session")
    vec={}
    for part in t.split(","):
        m=re.fullmatch(r"([a-z][a-z0-9-]*):([1-9][0-9]*)",part.strip())
        if not m: raise SystemExit(f"cannot read acknowledgement {part!r}; expected sender:N")
        snd,n=m.group(1),int(m.group(2))
        if snd==role: raise SystemExit("a participant does not acknowledge its own mail")
        if snd not in others: raise SystemExit(f"unknown sender {snd!r} (senders: {', '.join(others)})")
        if snd in vec: raise SystemExit(f"{snd} is named twice in the acknowledgement")
        vec[snd]=n
    return vec

def apply_ack(mb,s,role,through):
    """Advance `role`'s acknowledged cursor(s). Caller holds the lock.

    Only mail already printed to this role can be acknowledged: acking past
    `delivered_seq` would mark as read a message no reader was ever shown, which
    is the defect acknowledged delivery exists to remove."""
    vec=parse_ack(s,role,through)
    if schema(s)==2: return apply_ack_v2(mb,s,role,vec)
    through=next(iter(vec.values()))
    if delivery(s)!="ack": return f"ACK_NOT_NEEDED delivery={delivery(s)}"
    p=mb.cursor(s,role); c=readj(p,{}) or {}
    acked=int(c.get("peer_seq",0)); dl=max(acked,int(c.get("delivered_seq",0)))
    if through>dl:
        raise SystemExit(f"cannot ack #{through}: only #{dl} has been delivered to {role}"
                         +(f"; valid range #{acked+1}..#{dl}" if dl>acked else "; nothing delivered is unacknowledged"))
    if through<=acked: return f"ACKED through={acked} (already)"
    c["peer_seq"]=through
    c["delivered_counts"]={k:v for k,v in (c.get("delivered_counts") or {}).items() if int(k)>through}
    atomic(p,c); return f"ACKED through={through}"

SCALAR_MAIL=("peer_seq","delivered_seq","delivered_counts")
SCALAR_HEALTH={"peer_health_generation":"gen","last_actionable_health":"last","resume_seen":"resume_seen"}

def v2_cursor(s,role,c):
    """A schema-2 cursor in its one shape: {from, health, stale_marks}.

    Every reader goes through here, so a cursor written in the older scalar
    shape (a schema-2 pair created before per-sender cursors) is migrated
    once, the same way, whichever command touches it first, and no scalar
    mail or health field survives next to its per-sender replacement."""
    others=[r for r in participants(s) if r!=role]
    c=dict(c or {}); frm=c.setdefault("from",{}); hs=c.setdefault("health",{}); c.setdefault("stale_marks",[])
    legacy=any(k in c for k in SCALAR_MAIL) or any(k in c for k in SCALAR_HEALTH)
    if legacy and len(others)==1:
        peer=others[0]; st=frm.setdefault(peer,{"peer_seq":0,"delivered_seq":0,"delivered_counts":{}})
        st["peer_seq"]=max(int(st.get("peer_seq",0)),int(c.get("peer_seq") or 0))
        st["delivered_seq"]=max(int(st.get("delivered_seq",0)),int(c.get("delivered_seq") or 0))
        st["delivered_counts"]={**dict(c.get("delivered_counts") or {}),**dict(st.get("delivered_counts") or {})}
        h=hs.setdefault(peer,{})
        for old,new in SCALAR_HEALTH.items():
            if c.get(old) is not None and h.get(new) is None: h[new]=c[old]
        if "gen" in h: h["gen"]=int(h["gen"] or 0)
    # `stale_wait_seq` was the one-wait marker; schema 2 keeps one marker per
    # (wait, silent recipient) in `stale_marks` instead.
    for k in (*SCALAR_MAIL,*SCALAR_HEALTH,"stale_wait_seq"): c.pop(k,None)
    for snd in others:
        st=frm.setdefault(snd,{"peer_seq":0,"delivered_seq":0,"delivered_counts":{}})
        st.setdefault("peer_seq",0); st.setdefault("delivered_seq",0); st.setdefault("delivered_counts",{})
    return c

def apply_ack_v2(mb,s,role,vec):
    """All-or-nothing: every component is validated before any is applied."""
    if delivery(s)!="ack": return f"ACK_NOT_NEEDED delivery={delivery(s)}"
    p=mb.cursor(s,role); raw=readj(p,{}) or {}; c=v2_cursor(s,role,raw); frm=c["from"]
    plan=[]
    for snd,n in vec.items():
        # Existence and visibility first, before any "already acknowledged"
        # shortcut: a cursor that passed over unaddressed mail must not make an
        # explicit acknowledgement of that mail look valid.
        m=find_msg(mb,s,f"{snd}:{n}")
        if not m: raise SystemExit(f"cannot ack {snd}:{n}: there is no such message")
        if not visible(m,role): raise SystemExit(f"cannot ack {snd}:{n}: it is not mail addressed to {role}")
        st=frm.get(snd) or {}; acked=int(st.get("peer_seq",0)); dl=max(acked,int(st.get("delivered_seq",0)))
        if n<=acked: continue
        if n>dl: raise SystemExit(f"cannot ack {snd}:{n}: only {snd}:{dl} has been delivered to {role}")
        plan.append((snd,n))
    if not plan:
        # Nothing new to acknowledge, but a cursor migrated from the older shape
        # is still written back: this command succeeded, and the next reader
        # should not find the scalar fields again.
        if c!=raw: atomic(p,c)
        return "ACKED (already) "+",".join(f"{k}:{v}" for k,v in vec.items())
    for snd,n in plan:
        st=frm.setdefault(snd,{"peer_seq":0,"delivered_seq":0,"delivered_counts":{}})
        st["peer_seq"]=n
        st["delivered_counts"]={k:v for k,v in (st.get("delivered_counts") or {}).items() if int(k)>n}
    atomic(p,c); return "ACKED "+",".join(f"{snd}:{n}" for snd,n in plan)

def unacked_v2(mb,s,role):
    """`[(sender, first, last)]` of mail printed to `role` but not acknowledged."""
    if delivery(s)!="ack": return []
    frm=v2_cursor(s,role,readj(mb.cursor(s,role),{}) or {})["from"]
    return [(snd,int(st.get("peer_seq",0))+1,int(st.get("delivered_seq",0))) for snd,st in sorted(frm.items())
            if int(st.get("delivered_seq",0))>int(st.get("peer_seq",0))]

def unacked_range(mb,s,role):
    """`(first, last)` of mail printed to `role` but not acknowledged, or None."""
    if delivery(s)!="ack": return None
    c=readj(mb.cursor(s,role),{}) or {}; acked=int(c.get("peer_seq",0)); dl=int(c.get("delivered_seq",0))
    return (acked+1,dl) if dl>acked else None

def consume(mb,role,stale,expect_sid=None):
    """Return `(message_or_None, commit)`; `commit()` persists the read cursor.

    The cursor is deliberately NOT advanced in here. A caller that cannot deliver
    the message — a broken pipe, an encoder that rejects a character — must be
    able to leave it unread so the next `watch` redelivers it. Advancing first
    dropped peer mail permanently on any output failure, recoverable only from
    `transcript`.

    Under `ack` delivery the read cursor is never advanced here at all, even on
    a successful print: printing proves only that stdout took the bytes, not that
    a model read them, and an orphaned watcher once swallowed peer mail that way.
    The commit records the delivery instead, and the message keeps coming back,
    marked REDELIVERED, until the role acknowledges it (`ack`, or `--ack-through`).
    """
    s=require(mb,role,allow_paused=True)
    if expect_sid and s["session_id"]!=expect_sid: raise SystemExit(f"SESSION_SWITCHED expected={expect_sid} active={s['session_id']}")
    if schema(s)==2: return consume_v2(mb,s,role,stale,expect_sid)
    acking=delivery(s)=="ack"
    c=readj(mb.cursor(s,role),{}) or {}; entry=json.loads(json.dumps(c)); msgs=unread(mb,s,role,c)
    def commit():
        if not acking: atomic(mb.cursor(s,role),c); return
        if c==entry: return
        # Merged under the lock, so an `ack` landing between this read and this
        # write is kept rather than overwritten by the stale snapshot.
        with Lock(mb.lock):
            cur=readj(mb.cursor(s,role),{}) or {}
            c["peer_seq"]=max(int(cur.get("peer_seq",0)),int(c.get("peer_seq",0)))
            c["delivered_seq"]=max(int(cur.get("delivered_seq",0)),int(c.get("delivered_seq",0)))
            counts={k:max(int(v),int((c.get("delivered_counts") or {}).get(k,0))) for k,v in (cur.get("delivered_counts") or {}).items()}
            counts.update({k:v for k,v in (c.get("delivered_counts") or {}).items() if k not in counts})
            c["delivered_counts"]={k:v for k,v in counts.items() if int(k)>c["peer_seq"]}
            atomic(mb.cursor(s,role),c)
    if msgs:
        n={}
        if acking:
            counts=c.setdefault("delivered_counts",{})
            for m in msgs: n[m["seq"]]=int(counts.get(str(m["seq"]),0))+1; counts[str(m["seq"])]=n[m["seq"]]
            c["delivered_seq"]=max(int(c.get("delivered_seq",0)),max(n))
        else:
            c["peer_seq"]=max(m["seq"] for m in msgs)
        # The unit goes in the live heading for the same reason it goes in the
        # transcript: a message stamped under the previous unit can be delivered
        # during this one, and without the label it reads as current.
        def head(m):
            u=f" [{unit_label(m.get('work_unit'),m.get('unit_id'))}]" if m.get("work_unit") else ""
            r=f" REDELIVERED n={n[m['seq']]}" if n.get(m["seq"],0)>1 else ""
            return f"PEER {m['role']} #{m['seq']} {m['kind']}{u}{snapshot_mark(m)}{' REPLY_REQUIRED' if m.get('expect_reply') else ''}{r}"
        return "\n\n".join(head(m)+("\n"+m['body'] if m.get('body') else "")+art_lines(m) for m in msgs), commit
    peer=the_peer(s,role)
    h=readj(mb.health(s,peer),{}) or {}; gen=int(h.get("generation",0)); seen=int(c.get("peer_health_generation",0)); status=h.get("status")
    if gen>seen:
        c["peer_health_generation"]=gen
        if status in ("rate_limited","paused","offline"):
            c["last_actionable_health"]=status; return f"PEER_HEALTH {peer} status={status} resume_at={h.get('resume_at') or 'unknown'} reason={h.get('reason') or 'unspecified'}", commit
        if status=="ready" and c.get("last_actionable_health") in ("rate_limited","paused","offline"):
            c["last_actionable_health"]="ready"; return f"PEER_HEALTH {peer} status=ready", commit
    if status=="rate_limited" and h.get("resume_at"):
        due=parse_ts(h["resume_at"])
        if due and time.time()>=due and c.get("resume_seen")!=h["resume_at"]:
            c["resume_seen"]=h["resume_at"]; return f"PEER_RESUME_DUE {peer} reset={h['resume_at']} (retry due; access not proven)", commit
    fresh=mb.active() or s
    if expect_sid and fresh["session_id"]!=expect_sid: raise SystemExit(f"SESSION_SWITCHED expected={expect_sid} active={fresh['session_id']}")
    s=fresh; w=s.get("waiting")
    if w and w.get("from_role")==role and c.get("stale_wait_seq")!=w.get("seq"):
        since=datetime.fromisoformat(w["since"].replace("Z","+00:00")).timestamp()
        if time.time()-since>=stale and status!="rate_limited": c["stale_wait_seq"]=w["seq"]; return f"PEER_STALE {peer} waiting_on={w['kind']}#{w['seq']} last_health={h.get('updated_at') or 'unknown'} {STALE_HINT}", commit
    return None, commit

def route_marks(m):
    """The directed-mail suffix of a schema-2 heading: recipients, id, lineage."""
    out=f" -> {','.join(m.get('to') or [])} id={m.get('msg_id')}"
    if m.get("reply_to"): out+=f" re={m['reply_to']}"
    if m.get("forward"): out+=" fwd"
    if m.get("broadcast"): out+=" broadcast"
    return out

def journal_after(mb,s,sender,after):
    p=mb.journal(s,sender); out=[]
    if p.exists():
        out=[m for m in journal_records(p) if int(m.get("seq",0))>after]
    return sorted(out,key=lambda m:int(m.get("seq",0)))

def consume_v2(mb,s,role,stale,expect_sid):
    """`consume` for schema 2: one cursor per sender, visible mail only.

    Mail not addressed to this role is never shown and never needs an
    acknowledgement: each sender's cursor moves across the unaddressed messages
    at its head, and stops before the first addressed message still unacked.
    Under print delivery printing advances the cursor, as in schema 1."""
    acking=delivery(s)=="ack"
    others=[r for r in participants(s) if r!=role]
    raw=readj(mb.cursor(s,role),{}) or {}; c=v2_cursor(s,role,raw); entry=json.loads(json.dumps(raw))
    frm=c["from"]
    out=[]; n={}
    for snd in others:
        st=frm.setdefault(snd,{"peer_seq":0,"delivered_seq":0,"delivered_counts":{}})
        head=True
        for m in journal_after(mb,s,snd,int(st.get("peer_seq",0))):
            gate=seat_gate(s,m,role) if visible(m,role) else "skip"
            # Held mail ends this sender's scan without moving the cursor past
            # it: the role may take the seat before its next read.
            if gate=="hold": break
            if gate=="skip":
                if head or not acking: st["peer_seq"]=int(m["seq"])
                continue
            if acking:
                head=False
                k=str(m["seq"]); cnt=int(st["delivered_counts"].get(k,0))+1
                st["delivered_counts"][k]=cnt; n[(snd,int(m["seq"]))]=cnt
                st["delivered_seq"]=max(int(st.get("delivered_seq",0)),int(m["seq"]))
            else:
                st["peer_seq"]=int(m["seq"])
            out.append(m)
    def commit():
        if c==entry: return
        with Lock(mb.lock):
            cur=readj(mb.cursor(s,role),{}) or {}
            cf=cur.get("from") or {}
            for snd,st in frm.items():
                o=cf.get(snd) or {}
                st["peer_seq"]=max(int(o.get("peer_seq",0)),int(st.get("peer_seq",0)))
                st["delivered_seq"]=max(int(o.get("delivered_seq",0)),int(st.get("delivered_seq",0)))
                counts={k:max(int(v),int(st["delivered_counts"].get(k,0))) for k,v in (o.get("delivered_counts") or {}).items()}
                counts.update({k:v for k,v in st["delivered_counts"].items() if k not in counts})
                st["delivered_counts"]={k:v for k,v in counts.items() if int(k)>st["peer_seq"]}
            # Health and stale markers are merged from the locked current cursor
            # too: a newer observation by another consumer must survive this
            # (older) snapshot. The higher generation wins; at an equal one,
            # neither side's recorded fields are dropped.
            ch=v2_cursor(s,role,cur).get("health") or {}
            for snd,o in ch.items():
                mine=c["health"].get(snd)
                if not mine or int(o.get("gen",0))>int(mine.get("gen",0)): c["health"][snd]=dict(o)
                elif int(o.get("gen",0))==int(mine.get("gen",0)):
                    for k,v in o.items():
                        if mine.get(k) is None: mine[k]=v
            c["stale_marks"]=sorted(set(c.get("stale_marks") or [])|set(cur.get("stale_marks") or []))
            atomic(mb.cursor(s,role),c)
    if out:
        # Senders interleave by time (C-8 leaves that order open), but each
        # sender's own mail stays in seq order: keyed by the latest `at` seen
        # so far in that sender's sequence, a record whose clock went backwards
        # (a clock step, an older build's record) can never overtake the mail
        # before it. `out` is built sender by sender, each in seq order.
        top={}; keyed=[]
        for m in out:
            t=max(top.get(m.get("role"),""),m.get("at","")); top[m.get("role")]=t
            keyed.append(((t,m.get("role",""),int(m.get("seq",0))),m))
        out=[m for _,m in sorted(keyed,key=lambda x:x[0])]
        def head_line(m):
            u=f" [{unit_label(m.get('work_unit'),m.get('unit_id'))}]" if m.get("work_unit") else ""
            cnt=n.get((m["role"],int(m["seq"])),0)
            rd=f" REDELIVERED n={cnt}" if cnt>1 else ""
            # With one peer there is nothing to disambiguate, so a schema-2 pair
            # keeps the historic heading. In a triad the reader needs to see who
            # else got it and which id to --reply-to or acknowledge.
            mk=route_marks(m) if len(others)>1 else ""
            return f"PEER {m['role']} #{m['seq']} {m['kind']}{u}{mk}{snapshot_mark(m)}{' REPLY_REQUIRED' if m.get('expect_reply') else ''}{rd}"
        return "\n\n".join(head_line(m)+("\n"+m['body'] if m.get('body') else "")+art_lines(m) for m in out), commit
    # Health and resume notices, per sender.
    hs=c["health"]; pool=seat_pool(s)
    for snd in others:
        # The two seat accounts never act on each other's health, only the
        # owner does, and each notice would cost a seat holder a turn.
        if role in pool and snd in pool: continue
        h=readj(mb.health(s,snd),{}) or {}; gen=int(h.get("generation",0)); hc=hs.setdefault(snd,{})
        status=h.get("status")
        if gen>int(hc.get("gen",0)):
            hc["gen"]=gen
            if status in ("rate_limited","paused","offline"):
                hc["last"]=status; return f"PEER_HEALTH {snd} status={status} resume_at={h.get('resume_at') or 'unknown'} reason={h.get('reason') or 'unspecified'}", commit
            if status=="ready" and hc.get("last") in ("rate_limited","paused","offline"):
                hc["last"]="ready"; return f"PEER_HEALTH {snd} status=ready", commit
        if status=="rate_limited" and h.get("resume_at"):
            due=parse_ts(h["resume_at"])
            if due and time.time()>=due and hc.get("resume_seen")!=h["resume_at"]:
                hc["resume_seen"]=h["resume_at"]; return f"PEER_RESUME_DUE {snd} reset={h['resume_at']} (retry due; access not proven)", commit
    # Stale waits: each of this role's waits, each silent recipient on its own
    # clock and its own once-only marker.
    fresh=mb.active() or s
    if expect_sid and fresh["session_id"]!=expect_sid: raise SystemExit(f"SESSION_SWITCHED expected={expect_sid} active={fresh['session_id']}")
    marks=c.setdefault("stale_marks",[])
    for mid,e in sorted(waiting_map(fresh).items()):
        if e.get("from")!=role: continue
        since=datetime.fromisoformat(e["since"].replace("Z","+00:00")).timestamp()
        if time.time()-since<stale: continue
        for rcp in e.get("pending") or []:
            key=f"{mid}>{rcp}"; h=readj(mb.health(fresh,rcp),{}) or {}
            if key in marks or h.get("status")=="rate_limited": continue
            marks.append(key)
            return f"PEER_STALE {rcp} waiting_on={e['kind']}#{mid} last_health={h.get('updated_at') or 'unknown'} {STALE_HINT}", commit
    return None, commit

def emit(text):
    """Write one delivery to stdout and prove it landed before the caller commits."""
    print(text); sys.stdout.flush()

def ack_first(mb,a):
    """Apply the command's --ack-through, when it gave one, before its own work."""
    if getattr(a,"ack_through",None) is None:
        return
    with Lock(mb.lock):
        apply_ack(mb,require(mb,a.role,allow_paused=True),a.role,a.ack_through)

def watch(a,block=True):
    mb=MB(root(a.repo)); end=None if not block or a.timeout==0 else time.monotonic()+a.timeout
    # A blocking watch belongs to the session it started on. Without this a fast
    # park+start hands the waiting navigator the NEW task's mail while it is
    # still holding the old task in context, with no join and no HELLO.
    s0=mb.active(); start_sid=(s0 or {}).get("session_id")
    if s0 and a.role in participants(s0): binding_notice(mb,s0,a.role)
    # "Acknowledge, then re-arm" as one command, so the skill's loop never has a
    # window where processed mail is still unacknowledged and redelivered.
    ack_first(mb,a)
    while True:
        owed_notices(mb)
        out,commit=consume(mb,a.role,a.stale_after,expect_sid=start_sid)
        if out: emit(out); commit(); return 0
        commit()
        if not block: return 0
        if end is not None and time.monotonic()>=end: return 1
        time.sleep(a.poll)

def health(a):
    mb=MB(root(a.repo)); resume=fmt_ts(parse_ts(a.resume_at)) if a.resume_at else None
    owed_notices(mb)
    # The health file and the pause it triggers must describe the same session.
    # Writing health first, unlocked, let a park+start land in between and pause
    # the replacement on the strength of the old session's transition.
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True)
        # Recovery is never declared, only demonstrated. Clearing a pause from
        # here would let either terminal restore its own writes by asserting the
        # peer is back — the automatic solo fallback the pause exists to prevent,
        # and `--role` is a protocol claim, not authentication. Reporting a peer
        # DOWN from evidence stays legal; reporting one BACK does not.
        if a.status=="ready" and a.role in pauses(s):
            raise SystemExit(f"{a.role} owns the recorded pause; it clears when that terminal runs `join`, or posts. It cannot be declared ready from here.")
        # Session first here too, and for the same reason in the opposite
        # direction. Writing health first meant a failed session write left the
        # peer recorded DOWN while guard-write still returned 0 — recorded
        # paused, mechanically writable, which is invariant 8 inverted. Now a
        # failed pause write applies nothing, and a failed health write leaves
        # the pause in force with a stale line: writes stay denied, and rerunning
        # the same command fixes it.
        seat,notes=None,[]
        if a.status=="rate_limited":
            first=a.role not in pauses(s)
            set_pause(s,a.role,{"role":a.role,"reason":a.reason or "rate_limit","resume_at":resume,"at":now()})
            seat,notes=seat_after_pause(mb,s,a.role,first); settle_status(s)
        stage_notices(s,notes); s["updated_at"]=now(); mb.save(s)
        mb.set_health(a.role,a.status,a.reason,resume,s=s)
    print(f"HEALTH role={a.role} status={a.status}"+(f" resume_at={resume}" if resume else ""))
    if seat: print(seat)
    post_notices(mb,s,notes); return 0

def append_fact(p,rec):
    """Append one delivery-fact record the way journals are appended: seal a
    torn tail first, escape raw line breaks, fsync. The caller holds the lock."""
    p.parent.mkdir(parents=True,exist_ok=True); seal_torn_tail(p)
    with p.open("a",encoding="utf-8",newline="\n") as f: f.write(journal_record(rec)); f.flush(); os.fsync(f.fileno())

def addressed_to(s,m,role):
    """Whether `role` is a recipient of `m`: the peer in a historic pair, or a
    named or broadcast recipient in a directed session."""
    if m.get("role")==role: return False
    if "to" not in m: return True
    return (role in (m.get("to") or []) or bool(m.get("broadcast"))) and seat_gate(s,m,role)=="deliver"

def refuse(code,why):
    print(f"REFUSED {code}: {why}",file=sys.stderr); return 5

ENDPOINT_TOKEN_ENV="PAIR_ENDPOINT_TOKEN"

def endpoint_live(ep):
    """Registered, not retired, and its lease (if any) not yet over."""
    exp=ep.get("expires_at") if ep else None
    return bool(ep and ep.get("active")) and not (exp and parse_ts(exp)<=time.time())

def endpoint_token_ok(ep):
    """Whether the caller holds the token minted when `ep` was registered.

    Only its hash is on disk, so a participant that can read the mailbox still
    cannot act as another's endpoint by accident or by a model's stray command.
    It is not a defence against a hostile process of the same OS user, which
    the threat model trusts. The token travels in the environment, never argv,
    which the process list shows."""
    tok=os.environ.get(ENDPOINT_TOKEN_ENV,"")
    if not tok: return "no_token"
    if not hmac.compare_digest(hashlib.sha256(tok.encode()).hexdigest(),str(ep.get("token_sha256",""))): return "bad_token"
    return None

def endpoint(a):
    """Register or retire this participant's delivery endpoint.

    Adapter plumbing: the host endpoints and wake adapters call it, not a
    person. Generations only ever rise for the life of the session, so a
    stale endpoint's acceptance can always be told apart; retiring keeps the
    record as a tombstone for exactly that reason."""
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    p=mb.endpoint(s,a.role)
    with mb.role_locked(s,a.role,closed_ok=True):
        old=readj(p) or {}
        if a.unregister:
            if not old.get("active"): return refuse("no_active_endpoint",f"{a.role} has no active endpoint to unregister")
            # An expired lease is over; retiring it needs no token, which is how a
            # restarted adapter that lost its token cleans up.
            bad=endpoint_token_ok(old) if endpoint_live(old) else None
            if bad: return refuse(bad,f"unregistering {a.role}'s endpoint needs the token it was registered with, in {ENDPOINT_TOKEN_ENV}")
            atomic(p,{**old,"active":False,"unregistered_at":now()})
            print(f"ENDPOINT {a.role} unregistered generation={old.get('generation')}"); return 0
        if not (a.transport and a.address): raise SystemExit("--register needs --transport and --address")
        # Replacing a live endpoint is rotation, and only its holder may rotate
        # it. Registering where none is active stays open: the mailbox has no
        # identity to check, so a receipt is a claim until the host binds the
        # endpoint to its process (spec D-8).
        # An expired lease is replaceable without its token: an adapter that died
        # with its token in memory must be able to come back in this session.
        # The new registration still takes a higher generation, so nothing the
        # old one accepted can be confused with the new one's.
        if endpoint_live(old):
            bad=endpoint_token_ok(old)
            if bad: return refuse(bad,f"{a.role} already has a live endpoint; replacing it needs its token in {ENDPOINT_TOKEN_ENV}")
        gen=int(old.get("generation",0))+1
        exp=fmt_ts(time.time()+a.ttl) if a.ttl else None
        token=secrets.token_hex(32)
        atomic(p,{"participant":a.role,"transport":a.transport,"address":a.address,"session_id":s["session_id"],
                  "generation":gen,"active":True,"registered_at":now(),"expires_at":exp,
                  "token_sha256":hashlib.sha256(token.encode()).hexdigest()})
    # The token is shown once, to the adapter that registered; it is the only
    # thing that can later accept for this endpoint.
    print(f"ENDPOINT {a.role} generation={gen}\nENDPOINT_TOKEN={token}"); return 0

def accept(a):
    """The endpoint's durable acceptance of one message: the only writer of a
    receipt. Validate, record with fsync, and only then answer, so a success
    without a durable receipt cannot happen. Idempotent per (msg_id, generation)."""
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    with mb.role_locked(s,a.role,closed_ok=True):
        ep=readj(mb.endpoint(s,a.role)) or {}
        if not ep.get("active"): return refuse("no_active_endpoint",f"{a.role} has no active endpoint")
        if not endpoint_live(ep): return refuse("expired_endpoint",f"{a.role}'s endpoint lease expired at {ep.get('expires_at')}; fall back to watch")
        if int(ep.get("generation",0))!=a.generation:
            return refuse("stale_generation",f"generation {a.generation} is not {a.role}'s current {ep.get('generation')}")
        bad=endpoint_token_ok(ep)
        if bad: return refuse(bad,f"only {a.role}'s registered endpoint may accept; it presents its token in {ENDPOINT_TOKEN_ENV}")
        m=find_msg(mb,s,a.msg_id)
        if not m: return refuse("unknown_message",f"no message {a.msg_id} in this session")
        if not addressed_to(s,m,a.role): return refuse("not_addressed",f"{a.msg_id} is not addressed to {a.role}")
        rp=mb.receipts(s,a.role)
        seen=any(r.get("msg_id")==a.msg_id and r.get("generation")==a.generation for r in (journal_records(rp) if rp.exists() else []))
        if not seen: append_fact(rp,{"msg_id":a.msg_id,"generation":a.generation,"at":now(),"fact":"accepted"})
    print(f"ACCEPTED msg_id={a.msg_id} generation={a.generation}"); return 0

def record_push(a):
    """The sender's log of one push attempt. `sent` means the endpoint answered
    success; it never means delivered or read."""
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    if not a.msg_id.startswith(a.role+":"): return refuse("not_own_message",f"{a.msg_id} was not written by {a.role}")
    m=find_msg(mb,s,a.msg_id)
    if not m: return refuse("unknown_message",f"no message {a.msg_id} in this session")
    if a.to not in participants(s) or not addressed_to(s,m,a.to):
        return refuse("not_addressed",f"{a.msg_id} is not addressed to {a.to}")
    with mb.role_locked(s,a.role,closed_ok=True):
        append_fact(mb.pushes(s,a.role),{"msg_id":a.msg_id,"to":a.to,"generation":a.generation,"at":now(),"outcome":a.outcome})
    print(f"PUSH_RECORDED msg_id={a.msg_id} to={a.to} outcome={a.outcome}"); return 0

# Push transport (spec §8b). A push is a wake-up only: it carries no message,
# and nothing depends on it (P-7). This implementation is a sender; listening
# is the endpoint host's job.
PUSH_DEADLINE=2.0
PUSH_REPLY_CAP=65536
PUSHES=[]  # (mb, session, message), queued by MB.post and sent by push_all

def push_address_ok(transport,address):
    """Whether a push may dial this endpoint at all (P-1): a well-formed address
    of a transport this platform supports. Anything else is never opened, so an
    endpoint record can never make a writer open an ordinary file."""
    if not isinstance(address,str): return False
    if transport=="pipe": return os.name=="nt" and re.fullmatch(r"\\\\\.\\pipe\\[^\\/:*?\"<>|]{1,200}",address) is not None
    if transport=="unix": return os.name!="nt" and hasattr(socket,"AF_UNIX") and os.path.isabs(address)
    return False

def push_one(transport,address,req,deadline,out):
    """One wake exchange (P-2). Leaves the outcome in out[0]; the caller treats
    a thread still running at the deadline as `timeout`."""
    line=(json.dumps(req,separators=(",",":"))+"\n").encode("utf-8"); buf=b""
    try:
        if transport=="unix":
            c=socket.socket(socket.AF_UNIX,socket.SOCK_STREAM)
            try:
                c.settimeout(max(0.01,deadline-time.monotonic())); c.connect(address); c.sendall(line)
                while b"\n" not in buf and len(buf)<PUSH_REPLY_CAP:
                    c.settimeout(max(0.01,deadline-time.monotonic())); d=c.recv(4096)
                    if not d: break
                    buf+=d
            finally: c.close()
        else:
            # A Windows pipe read has no timeout. The thread is a daemon: the
            # caller stops waiting at the deadline, and process exit cancels it
            # (P-4, short-lived writer).
            with open(address,"r+b",buffering=0) as f:
                f.write(line)
                while b"\n" not in buf and len(buf)<PUSH_REPLY_CAP:
                    d=f.read(4096)
                    if not d: break
                    buf+=d
    except socket.timeout: out[0]="timeout"; return
    except (OSError,ValueError): out[0]="failed"; return
    try: rep=json.loads(buf.split(b"\n",1)[0].decode("utf-8"))
    except (ValueError,UnicodeDecodeError): rep=None
    out[0]="sent" if isinstance(rep,dict) and rep.get("ok") is True else "refused"

def push_all():
    """Wake each recipient of each message this command appended that has a
    live endpoint, then record every attempt in the sender's push facts (P-3,
    D-6). Runs after the command, holding no lock. It never changes the
    command's exit status or output."""
    todo=list(PUSHES); PUSHES.clear(); resyncs=list(RESYNCS); RESYNCS.clear()
    if not (todo or resyncs) or os.environ.get("PAIR_NO_PUSH")=="1": return
    # Every step is isolated per recipient: one unreadable endpoint, or one
    # failed record, affects that recipient only (P-3). Nothing depends on a
    # push (P-7), so no failure here changes the command's exit status.
    jobs=[]
    for mb,s,m in todo:
        for r in participants(s):
            try:
                if r==m["role"] or not addressed_to(s,m,r): continue
                ep=readj(mb.endpoint(s,r))
                if not endpoint_live(ep) or not push_address_ok(ep.get("transport"),ep.get("address")): continue
                gen=ep.get("generation")
                if type(gen) is not int: continue
                req={"v":1,"op":"wake","session_id":s["session_id"],"to":r,"generation":gen,
                     "msg_id":m.get("msg_id") or f"{m['role']}:{m['seq']}","from":m["role"]}
                jobs.append((mb,s,m["role"],r,ep,req))
            except (OSError,ValueError,KeyError,TypeError,AttributeError): continue
    # Native wake (N-5) shares the one deadline: both kinds start together, and
    # neither waits for the other. A default session plans none.
    try: wakes=native_plan(todo,resyncs) if any(native(s) for _,s,_ in todo) or resyncs else []
    except (OSError,ValueError,KeyError,TypeError,AttributeError): wakes=[]
    if not jobs and not wakes: return
    deadline=time.monotonic()+PUSH_DEADLINE; running=[]
    if wakes: native_start(wakes,deadline)
    for job in jobs:
        out=["failed"]
        try:
            th=threading.Thread(target=push_one,args=(job[4]["transport"],job[4]["address"],job[5],deadline,out),daemon=True)
            th.start()
        except RuntimeError: th=None
        running.append((job,th,out))
    if wakes: native_finish(wakes,deadline)
    for _,th,_ in running:
        if th: th.join(max(0.0,deadline-time.monotonic()))
    for (mb,s,sender,r,_,req),th,out in running:
        outcome="timeout" if th and th.is_alive() else out[0]
        try:
            with mb.role_locked(s,sender,closed_ok=True):
                append_fact(mb.pushes(s,sender),{"msg_id":req["msg_id"],"to":r,"generation":req["generation"],"at":now(),"outcome":outcome})
        except (OSError,ValueError,SystemExit): continue

# Native wake (spec §8c). In a session started with `--wake native`, a post
# also wakes each recipient through the recipient's own host: `codex queue`
# for a Codex thread. It is a content-free hint, like a push: the journal stays
# the record, and nothing depends on a wake (N-8). A default session never
# reaches any of this: no binding, no fact, no process, no import.
NATIVE_PROTOCOL="1.5"
WAKE_RESERVE=0.35  # of the push deadline, kept for ending a cut process tree
UUID_RE=re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
HOST_NAME_RE=re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]{0,63}")
BOUND_AT_RE=re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")
MSG_ID_RE=re.compile(PARTICIPANT_RE+r":[1-9][0-9]{0,11}")
RESYNCS=[]  # (mb, session, role, binding generation), queued by a binding transition

def native(s):
    w=s.get("wake") if isinstance(s,dict) else None
    return isinstance(w,dict) and w.get("requested")=="native"

def host_of(role): return role.split("-",1)[0]

def resume_count(s):
    return sum(1 for e in (s.get("events") or []) if isinstance(e,dict) and e.get("event")=="resumed")

def binding_path(mb,s,role): return mb.file(s,"bindings",role,"json")
def wakes_path(mb,s,role): return mb.file(s,"wakes",role,"jsonl")

def read_binding(p):
    """The binding record at `p`: a dict, None when there is none, or
    `"malformed"` when the file exists but is not a JSON object. Never raises
    for a bad record: a binding only ever decides whether a hint is sent."""
    try: raw=p.read_bytes()
    except FileNotFoundError: return None
    except OSError: return "malformed"
    try: rec=json.loads(raw.decode("utf-8"))
    except ValueError: return "malformed"  # bad JSON and bytes that are not UTF-8 alike
    return rec if isinstance(rec,dict) else "malformed"

def binding_problem(s,role,rec):
    """Why `rec` is not a valid binding of `role` in `s` (N-2), as the skip
    reason a wake fact records, or None when it is valid."""
    if rec is None: return "no-binding"
    count=lambda v,lo: type(v) is int and v>=lo  # never a bool, never below lo
    if rec=="malformed" or not (type(rec.get("v")) is int and rec["v"]==1) or rec.get("role")!=role \
            or not count(rec.get("generation"),1) or not isinstance(rec.get("session_id"),str): return "malformed"
    if rec.get("retired") is True: return "retired"
    if rec.get("session_id")!=s.get("session_id"): return "foreign"
    host=rec.get("host"); text=lambda k,rx: isinstance(rec.get(k),str) and rx.fullmatch(rec[k]) is not None
    if host!=host_of(role) or not count(rec.get("resumes"),0) or not text("bound_at",BOUND_AT_RE) \
            or not (host=="codex" and text("thread_id",UUID_RE)
                    or host=="claude" and text("claude_session_id",UUID_RE) and text("session_name",HOST_NAME_RE)): return "malformed"
    if s.get("status")!="active" or rec["resumes"]!=resume_count(s): return "stale"
    return None

def binding_generation(rec):
    return rec["generation"] if isinstance(rec,dict) and type(rec.get("generation")) is int else 0

def own_generation(mb,s,role):
    """`role`'s own valid binding generation, or None."""
    rec=read_binding(binding_path(mb,s,role))
    return rec["generation"] if binding_problem(s,role,rec) is None else None

def host_name_check(a):
    if getattr(a,"host_name",None) and host_of(a.role)!="claude":
        raise SystemExit("--host-name is for a Claude participant")

def routing_identity(host,rec):
    """The fields a binding routes by (N-5a): Codex `thread_id`; Claude the
    session id and name together."""
    keys=("thread_id",) if host=="codex" else ("claude_session_id","session_name")
    return {k:rec.get(k) for k in keys}

def own_identity(role,host_name):
    """This terminal's own routing identity from its environment (N-3), as
    `(identity, None)` or `(None, reason)`."""
    if host_of(role)=="codex":
        tid=os.environ.get("CODEX_THREAD_ID")
        if not tid: return None,"no-thread-id"
        return ({"thread_id":tid},None) if UUID_RE.fullmatch(tid) else (None,"malformed")
    cid=os.environ.get("CLAUDE_CODE_SESSION_ID")
    if not cid: return None,"no-session-id"
    if not UUID_RE.fullmatch(cid): return None,"malformed"
    if not host_name: return None,"no-host-name"
    if not HOST_NAME_RE.fullmatch(host_name): return None,"malformed"
    return {"claude_session_id":cid,"session_name":host_name},None

def bind_native(mb,s,role,host_name=None,rebinding=False):
    """Write `role`'s binding from its own environment (N-2, N-3). Only in a
    native-wake session, and only for a Codex or Claude participant: Codex
    from its own `CODEX_THREAD_ID`, Claude from its own
    `CLAUDE_CODE_SESSION_ID` plus the name passed with `--host-name`.
    Returns `("bound", generation)` on a binding transition (N-5a),
    `("same", generation)` when that identity is already bound, or
    `("refused", reason)`; None when the session or host has no binding.
    A Claude participant that is the only Claude in the session, and gave no
    identity, is skipped silently: no direction could use its binding."""
    host=host_of(role)
    if not native(s) or host not in ("codex","claude"): return None
    p=binding_path(mb,s,role)
    ident,why=own_identity(role,host_name)
    if why:
        if host=="claude" and not rebinding and not host_name and not any(host_of(r)=="claude" for r in participants(s) if r!=role):
            return None
        old=read_binding(p)
        keeps=f"binding generation={old['generation']} stays until unbind or rebind" if binding_problem(s,role,old) is None else "mailbox wake only"
        print(f"WAKE_BINDING_SKIPPED role={role} reason={why}; {keeps}",file=sys.stderr); return ("refused",why)
    with mb.role_locked(s,role):
        old=read_binding(p)
        if binding_problem(s,role,old) is None and routing_identity(host,old)==ident: return ("same",old["generation"])
        gen=binding_generation(old)+1
        p.parent.mkdir(parents=True,exist_ok=True)
        atomic(p,{"v":1,"session_id":s["session_id"],"role":role,"host":host,**ident,
                  "generation":gen,"resumes":resume_count(s),"bound_at":now()})
    RESYNCS.append((mb,s,role,gen))
    return ("bound",gen)

def binding_notice(mb,s,role):
    """A read-only command's one-line notice that this terminal's own host id
    is not the one its binding names (N-3). It never writes."""
    host=host_of(role)
    if not native(s) or host not in ("codex","claude"): return
    key="thread_id" if host=="codex" else "claude_session_id"
    mine=os.environ.get("CODEX_THREAD_ID" if host=="codex" else "CLAUDE_CODE_SESSION_ID"); rec=read_binding(binding_path(mb,s,role))
    if mine and binding_problem(s,role,rec) is None and rec.get(key)!=mine:
        print(f"BINDING_MISMATCH role={role} run=rebind",file=sys.stderr)

def rebind(a):
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    if not native(s): raise SystemExit("REBIND_REFUSED: this session did not request native wake (start --wake native)")
    host=host_of(a.role)
    if host not in ("codex","claude"): raise SystemExit(f"REBIND_REFUSED: {a.role} has no native wake binding; its mail arrives by the mailbox wake")
    if a.host_name and host!="claude": raise SystemExit("REBIND_REFUSED: --host-name is for a Claude participant")
    # A Claude rebind always names the session afresh, as its host reports it
    # now: a stored name may no longer be this session's (N-3).
    how,val=bind_native(mb,s,a.role,a.host_name,rebinding=True)
    if how=="refused": return 1
    native_inputs(mb,s,a.role,a.wake_inputs)
    print(f"BOUND role={a.role} generation={val}"+(" unchanged" if how=="same" else "")); return 0

def unbind(a):
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    p=binding_path(mb,s,a.role)
    with mb.role_locked(s,a.role):
        old=read_binding(p)
        if old is None or (isinstance(old,dict) and old.get("retired") is True):
            print(f"NOT_BOUND role={a.role}"); return 0
        gen=binding_generation(old)+1
        atomic(p,{"v":1,"session_id":s["session_id"],"role":a.role,"retired":True,"generation":gen,
                  "retired_at":now(),"reason":a.reason or "unbind"})
    print(f"UNBOUND role={a.role} generation={gen}"); return 0

# Waiter policy and wake proofs (N-1, N-10, N-11). The inputs a proof is
# fingerprinted over are attested by each participant from its own host: the
# harness launches no host to read them, and accepts only these keys and values.
VERSION_RE=re.compile(r"[0-9]+\.[0-9]+\.[0-9]+([-+.][0-9A-Za-z.-]+)?")
INPUT_RULES={
    "codex":{"host_version":VERSION_RE,"attach":{"daemon","embedded"},"app_server":VERSION_RE,
             "permission_class":{"read-only","workspace-write","danger-full-access","bypass"}},
    "claude":{"host_version":VERSION_RE,"inbound":{"accept","unset","refuse"},
              "permission_class":{"default","acceptEdits","plan","plan-bypass-available","auto","dontAsk","bypassPermissions"}},
}
ATTEST={"no-waiter","turn-ended","hint-started-turn"}
# The only directions a proof can describe, and the wake fact each must cite.
NATIVE_PROOF_OUTCOME={"codex-queue":"submitted","claude-sendmessage":"instructed"}
WAITER_OFF="native-waiter-off"

def inputs_path(mb,s,role): return mb.sd(s)/"inputs"/f"{role}.json"
def waiters_path(mb,s,role): return mb.sd(s)/"waiters"/f"{role}.json"
def proofs_path(mb,s,role): return mb.sd(s)/"proofs"/f"{role}.jsonl"

def parse_inputs(role,text):
    """`k=v,...` for `role`'s host, every key known and every value valid, every
    key present; (inputs, None) or (None, reason)."""
    rules=INPUT_RULES.get(host_of(role))
    if not rules: return None,"no-inputs-for-host"
    out={}
    for part in (text or "").split(","):
        k,eq,v=part.strip().partition("=")
        if not eq or k not in rules or k in out: return None,f"bad-key:{k or '-'}"
        ok=rules[k].fullmatch(v) is not None if hasattr(rules[k],"fullmatch") else v in rules[k]
        if not ok: return None,f"bad-value:{k}"
        out[k]=v
    missing=sorted(set(rules)-set(out))
    return (None,"missing:"+"+".join(missing)) if missing else (out,None)

def own_binding(mb,s,role):
    """`role`'s valid binding when this terminal's own host id is the one it
    names, else None: inputs and proofs are written only from that identity."""
    rec=read_binding(binding_path(mb,s,role))
    if binding_problem(s,role,rec) is not None: return None
    host=host_of(role)
    mine=os.environ.get("CODEX_THREAD_ID" if host=="codex" else "CLAUDE_CODE_SESSION_ID")
    key="thread_id" if host=="codex" else "claude_session_id"
    return rec if mine and rec.get(key)==mine else None

def read_obj(p):
    """A JSON object from `p`, or None when it is missing, unreadable, malformed
    or not an object: a damaged record never decides anything and never raises."""
    try: rec=readj(p)
    except (OSError,ValueError,TypeError): return None
    return rec if isinstance(rec,dict) else None

def inputs_snapshot(mb,s,role):
    """`(generation, inputs)` from one read of `role`'s binding and inputs, when
    the inputs were attested under that valid binding; else None."""
    b=read_binding(binding_path(mb,s,role))
    if binding_problem(s,role,b) is not None: return None
    rec=read_obj(inputs_path(mb,s,role))
    if rec is None or rec.get("v")!=1 or rec.get("session_id")!=s["session_id"] or rec.get("role")!=role \
            or rec.get("host")!=host_of(role) or rec.get("evidence")!="attested" \
            or type(rec.get("generation")) is not int or rec.get("generation")!=b["generation"] \
            or rec.get("identity")!=routing_identity(host_of(role),b): return None
    raw=rec.get("inputs")
    if not isinstance(raw,dict) or not all(isinstance(k,str) and isinstance(v,str) for k,v in raw.items()): return None
    inp,why=parse_inputs(role,",".join(f"{k}={v}" for k,v in raw.items()))
    return None if why else (b["generation"],inp)

def fingerprint_of(sender,recipient,a,b):
    norm={"sender":{"host":host_of(sender),**a},"recipient":{"host":host_of(recipient),**b}}
    return hashlib.sha256(json.dumps(norm,sort_keys=True,separators=(",",":")).encode()).hexdigest()

def proof_row_ok(s,sender,recipient,r):
    """Whether a proof row has the exact shape `wake-proof` writes for this direction."""
    return (isinstance(r,dict) and r.get("v")==1 and r.get("session_id")==s["session_id"]
            and r.get("recipient_role")==recipient and r.get("sender_role")==sender
            and r.get("direction")=={"from_host":host_of(sender),"to_host":host_of(recipient)}
            and wake_route(sender,recipient) in NATIVE_PROOF_OUTCOME
            and r.get("evidence")=="attested" and r.get("attest")==sorted(ATTEST)
            and isinstance(r.get("proved_msg_id"),str) and r["proved_msg_id"].startswith(sender+":")
            and isinstance(r.get("settings_fingerprint"),str)
            and type(r.get("sender_generation")) is int and type(r.get("recipient_generation")) is int)

def proof_state(mb,s,sender,recipient):
    """`valid`, `invalid` or `none` for the direction sender -> recipient (N-11),
    computed now: the newest row for the direction well formed, both bindings
    at its generations, both inputs current, the fingerprint unchanged."""
    p=proofs_path(mb,s,recipient)
    try: recs=[r for r in (journal_records(p) if p.exists() else []) if isinstance(r,dict) and r.get("sender_role")==sender]
    except (OSError,ValueError): return "invalid"
    if not recs: return "none"
    rec=recs[-1]
    if not proof_row_ok(s,sender,recipient,rec): return "invalid"
    a,b=inputs_snapshot(mb,s,sender),inputs_snapshot(mb,s,recipient)
    if a is None or b is None or [a[0],b[0]]!=[rec["sender_generation"],rec["recipient_generation"]] \
            or fingerprint_of(sender,recipient,a[1],b[1])!=rec["settings_fingerprint"]: return "invalid"
    return "valid"

def senders_into(s,role): return [r for r in participants(s) if r!=role]

def waiter_off_problem(mb,s,role):
    """Why `off` cannot take effect for `role` now (N-10), or None."""
    if WAITER_OFF not in (s.get("requires") or []): return "session-not-started-with-allow-waiter-off"
    for snd in senders_into(s,role):
        st=proof_state(mb,s,snd,role)
        if st!="valid": return f"proof-{st}:{snd}->{role}"
    return None

def effective_waiter(mb,s,role):
    rec=read_obj(waiters_path(mb,s,role))
    if rec is None or rec.get("policy")!="off" or rec.get("session_id")!=s["session_id"]: return "keep",None
    why=waiter_off_problem(mb,s,role)
    return ("keep",why) if why else ("off",None)

def write_waiter(mb,s,role,policy,reason=None):
    p=waiters_path(mb,s,role); p.parent.mkdir(parents=True,exist_ok=True)
    old=read_obj(p); gen=(old.get("generation") if old and type(old.get("generation")) is int else 0)+1
    rec={"v":1,"session_id":s["session_id"],"role":role,"policy":policy,"generation":gen,"at":now()}
    if reason: rec["reason"]=reason
    atomic(p,rec)

def native_inputs(mb,s,role,text,waiter=None):
    """After a join or rebind of a native-wake session: record the role's fresh
    attested inputs, or retire them when none were given (nothing is inferred
    from an old record); then settle its waiter policy. An `off` that no longer
    holds is reset to `keep`, so only a fresh explicit `--waiter off` restores it."""
    if not native(s) or host_of(role) not in INPUT_RULES: return
    p=inputs_path(mb,s,role)
    with mb.role_locked(s,role):
        if text:
            inp,why=parse_inputs(role,text); b=own_binding(mb,s,role)
            if why or b is None:
                print(f"WAKE_INPUTS_REFUSED role={role} reason={why or 'no-own-binding'}",file=sys.stderr)
                if p.exists(): p.unlink()
            else:
                p.parent.mkdir(parents=True,exist_ok=True)
                atomic(p,{"v":1,"session_id":s["session_id"],"role":role,"host":host_of(role),"generation":b["generation"],
                          "identity":routing_identity(host_of(role),b),"inputs":inp,"evidence":"attested","at":now()})
        elif p.exists(): p.unlink()
        stored=read_obj(waiters_path(mb,s,role))
        if waiter=="off":
            why=waiter_off_problem(mb,s,role)
            if why:
                print(f"WAITER_OFF_REFUSED role={role} reason={why}; policy keep",file=sys.stderr); write_waiter(mb,s,role,"keep",why)
            else: write_waiter(mb,s,role,"off")
        elif waiter=="keep": write_waiter(mb,s,role,"keep")
        elif isinstance(stored,dict) and stored.get("policy")=="off":
            why=waiter_off_problem(mb,s,role)
            if why:
                write_waiter(mb,s,role,"keep",why)
                print(f"WAITER_KEEP role={role} reason={why}; re-arm your waiter",file=sys.stderr)

def wake_proof(a):
    """The recipient records that a hint started a new turn with no waiter running (N-11)."""
    mb=MB(root(a.repo)); s=require(mb,a.role,allow_paused=True)
    def refuse(why): raise SystemExit(f"WAKE_PROOF_REFUSED role={a.role} reason={why}")
    if not native(s): refuse("not-a-native-wake-session")
    if set(x.strip() for x in (a.attest or "").split(","))!=ATTEST: refuse("attest-needs:"+",".join(sorted(ATTEST)))
    m=MSG_ID_RE.fullmatch(a.msg_id or "")
    if not m: refuse("bad-msg-id")
    sender,_,seq=a.msg_id.rpartition(":")
    if sender not in participants(s) or sender==a.role: refuse("bad-sender")
    want=NATIVE_PROOF_OUTCOME.get(wake_route(sender,a.role))
    if want is None: refuse(f"route-not-native:{wake_route(sender,a.role)}")
    jp=mb.journal(s,sender)
    try: msg=next((r for r in (journal_records(jp) if jp.exists() else []) if str(r.get("seq"))==seq),None)
    except (OSError,ValueError): msg=None
    if msg is None or not addressed_to(s,msg,a.role): refuse("message-not-addressed-to-role")
    with mb.role_locked(s,a.role):
        # One snapshot under the recipient's lock: its binding, both inputs and
        # the cited fact are read together, so a rebind cannot mix generations.
        if own_binding(mb,s,a.role) is None: refuse("no-own-binding")
        snd,rcp=inputs_snapshot(mb,s,sender),inputs_snapshot(mb,s,a.role)
        if snd is None or rcp is None: refuse("inputs-not-current")
        wp=wakes_path(mb,s,sender)
        try: facts=[f for f in (journal_records(wp) if wp.exists() else []) if isinstance(f,dict) and f.get("msg_id")==a.msg_id
                    and f.get("to")==a.role and f.get("trigger","append")=="append"]
        except (OSError,ValueError): facts=[]
        f=facts[-1] if facts else {}
        if f.get("outcome")!=want or f.get("via")!=wake_route(sender,a.role) or f.get("binding_generation")!=rcp[0] \
                or f.get("sender_generation")!=snd[0]: refuse("no-matching-wake")
        ins={sender:snd[1],a.role:rcp[1]}
        rec={"v":1,"session_id":s["session_id"],"recipient_role":a.role,"sender_role":sender,
             "direction":{"from_host":host_of(sender),"to_host":host_of(a.role)},"proved_msg_id":a.msg_id,
             "host_versions":{r:ins[r]["host_version"] for r in ins},"attach":{r:ins[r]["attach"] for r in ins if "attach" in ins[r]},
             "settings_fingerprint":fingerprint_of(sender,a.role,snd[1],rcp[1]),"sender_generation":snd[0],"recipient_generation":rcp[0],
             "evidence":"attested","attest":sorted(ATTEST),"proved_at":now()}
        p=proofs_path(mb,s,a.role); p.parent.mkdir(parents=True,exist_ok=True); append_fact(p,rec)
    print(f"PROVED {sender}->{a.role} msg={a.msg_id} evidence=attested"); return 0

def notifier_live(repo,role,sid,thread):
    st=read_obj(Path(repo)/PAIR_DIR/"notifier"/f"{role}.json")  # optional adapter state: damage reads as not live
    return st is not None and notifier_proc_live(st,sid,thread)

def notifier_proc_live(st,sid,thread):
    """Whether a notifier state record names a running notifier for this session
    and thread: its pid and its start time both match."""
    pid=pid_of(st.get("pid"))
    return bool(pid and st.get("session_id")==sid and st.get("thread")==thread and st.get("pid_started") is not None
                and process_exists(pid) is True and process_start_time(pid)==st.get("pid_started"))

def wake_lines(mb,s,repo):
    """N-12: one WAKE line per ordered pair and one WAITER line per participant,
    native-wake sessions only."""
    if not native(s): return []
    out=[]; ps=participants(s)
    for snd in ps:
        wp=wakes_path(mb,s,snd)
        try: facts=journal_records(wp) if wp.exists() else []
        except (OSError,ValueError): facts=[]
        facts=[f for f in facts if isinstance(f,dict)]
        for r in ps:
            if r==snd: continue
            b=read_binding(binding_path(mb,s,r)); why=binding_problem(s,r,b)
            state=f"bound gen={b['generation']}" if why is None else ("missing" if why=="no-binding" else why)
            last=next((f.get("outcome") for f in reversed(facts) if f.get("to")==r),None) or "-"
            out.append(f"WAKE {snd}->{r} via={wake_route(snd,r)} binding={state} last={last} proof={proof_state(mb,s,snd,r)}")
    for r in ps:
        pol,why=effective_waiter(mb,s,r)
        line=f"WAITER {r} policy={pol}"
        if host_of(r)=="codex":
            b=read_binding(binding_path(mb,s,r))
            th=b.get("thread_id") if binding_problem(s,r,b) is None else None
            if not (th and notifier_live(repo,r,s["session_id"],th)): line+=" fallback not running (notifier check only)"
        out.append(line)
    return out

def wake_route(sender,recipient):
    """The mechanism N-5 selects for a (sender, recipient) pair, by host."""
    sh,rh=host_of(sender),host_of(recipient)
    if "localpilot" in (sh,rh): return "localpilot"
    if rh=="codex": return "codex-queue"
    if sh=="claude" and rh=="claude": return "claude-sendmessage"
    return "mailbox"

class WakeLate(Exception):
    """The cut point passed, or a cut arrived, before the process could run."""

class WakeRun:
    """One bounded `codex queue` process tree, shared by its worker thread and
    the dispatcher. `cancel` is set without any lock, so a cut never waits on a
    slow launch. The process is started, ended and its job handle (Windows)
    closed or its process group (POSIX) reaped only under `lock`, after
    `done` is set, so a cut can never reach a closed handle or a recycled
    group id."""
    def __init__(self):
        self.lock=threading.Lock(); self.cancel=threading.Event(); self.proc=None; self.job=None
        # POSIX: set (never cleared) just before the last cancel check that
        # precedes the creation call, and set once that call has returned and a
        # cancelled start was ended; see cut_wake.
        self.launch_begun=threading.Event(); self.launch_done=threading.Event()
        self.started=False; self.done=False

def wake_can_bound(osmod=os):
    """Whether this host can bound a wake's process tree: always on Windows
    (job objects); on POSIX only with waitid and WNOWAIT, detected by
    feature, never by version (macOS Python before 3.13 has no waitid)."""
    return osmod.name=="nt" or all(hasattr(osmod,n) for n in ("waitid","WNOWAIT","P_PID","WEXITED","killpg"))

PROC_THREAD_ATTRIBUTE_HANDLE_LIST=0x00020002
PROC_THREAD_ATTRIBUTE_JOB_LIST=0x0002000D
EXTENDED_STARTUPINFO_PRESENT=0x00080000
STARTF_USESTDHANDLES=0x00000100

@functools.lru_cache(maxsize=None)
def wake_win():
    """The Win32 calls and structures a wake's start needs (Windows only), on a
    private kernel32 instance: `(k32, STARTUPINFOEXW, PROCESS_INFORMATION,
    SECURITY_ATTRIBUTES)`."""
    import ctypes
    from ctypes import wintypes as wt
    class STARTUPINFOW(ctypes.Structure):
        _fields_=[("cb",wt.DWORD),("lpReserved",wt.LPWSTR),("lpDesktop",wt.LPWSTR),("lpTitle",wt.LPWSTR),
                  ("dwX",wt.DWORD),("dwY",wt.DWORD),("dwXSize",wt.DWORD),("dwYSize",wt.DWORD),
                  ("dwXCountChars",wt.DWORD),("dwYCountChars",wt.DWORD),("dwFillAttribute",wt.DWORD),
                  ("dwFlags",wt.DWORD),("wShowWindow",wt.WORD),("cbReserved2",wt.WORD),("lpReserved2",ctypes.c_void_p),
                  ("hStdInput",wt.HANDLE),("hStdOutput",wt.HANDLE),("hStdError",wt.HANDLE)]
    class STARTUPINFOEXW(ctypes.Structure):
        _fields_=[("StartupInfo",STARTUPINFOW),("lpAttributeList",ctypes.c_void_p)]
    class PROCESS_INFORMATION(ctypes.Structure):
        _fields_=[("hProcess",wt.HANDLE),("hThread",wt.HANDLE),("dwProcessId",wt.DWORD),("dwThreadId",wt.DWORD)]
    class SECURITY_ATTRIBUTES(ctypes.Structure):
        _fields_=[("nLength",wt.DWORD),("lpSecurityDescriptor",ctypes.c_void_p),("bInheritHandle",wt.BOOL)]
    k32=ctypes.WinDLL("kernel32",use_last_error=True)
    size=ctypes.POINTER(ctypes.c_size_t)
    for name,restype,argtypes in (
            ("InitializeProcThreadAttributeList",wt.BOOL,(ctypes.c_void_p,wt.DWORD,wt.DWORD,size)),
            ("UpdateProcThreadAttribute",wt.BOOL,(ctypes.c_void_p,wt.DWORD,ctypes.c_size_t,ctypes.c_void_p,ctypes.c_size_t,ctypes.c_void_p,ctypes.c_void_p)),
            ("DeleteProcThreadAttributeList",None,(ctypes.c_void_p,)),
            ("CreateProcessW",wt.BOOL,(wt.LPCWSTR,wt.LPWSTR,ctypes.c_void_p,ctypes.c_void_p,wt.BOOL,wt.DWORD,
                                      ctypes.c_void_p,wt.LPCWSTR,ctypes.c_void_p,ctypes.POINTER(PROCESS_INFORMATION))),
            ("CreateFileW",wt.HANDLE,(wt.LPCWSTR,wt.DWORD,wt.DWORD,ctypes.c_void_p,wt.DWORD,wt.DWORD,wt.HANDLE)),
            ("WaitForSingleObject",wt.DWORD,(wt.HANDLE,wt.DWORD)),
            ("GetExitCodeProcess",wt.BOOL,(wt.HANDLE,ctypes.POINTER(wt.DWORD))),
            ("ResumeThread",wt.DWORD,(wt.HANDLE,)),
            ("CloseHandle",wt.BOOL,(wt.HANDLE,))):
        function=getattr(k32,name); function.restype,function.argtypes=restype,argtypes
    return k32,STARTUPINFOEXW,PROCESS_INFORMATION,SECURITY_ATTRIBUTES

class WinProc:
    """A process started by spawn_in_job: its own process and thread handles."""
    def __init__(self,handle,thread,pid):
        self.handle=handle; self.thread=thread; self.pid=pid; self.returncode=None
    def resume(self):
        previous=wake_win()[0].ResumeThread(self.thread)
        if previous==RESUME_FAILED: raise win_failure("ResumeThread")
        if previous!=1: raise ContainmentError(f"process {self.pid} was suspended {previous} times, not once")
    def wait(self):
        import ctypes
        from ctypes import wintypes
        k32=wake_win()[0]; k32.WaitForSingleObject(self.handle,0xFFFFFFFF)
        code=wintypes.DWORD()
        if not k32.GetExitCodeProcess(self.handle,ctypes.byref(code)): raise win_failure("GetExitCodeProcess")
        self.returncode=code.value; return self.returncode
    def close(self):
        k32=wake_win()[0]
        for h in (self.handle,self.thread):
            if h: k32.CloseHandle(h)
        self.handle=self.thread=None

def spawn_in_job(job,argv):
    """Create `argv` suspended and already inside `job`: one CreateProcessW
    call with a job-list attribute, so there is no moment when the process
    exists outside the job (and, the job being kill-on-close, no way for it to
    outlive this process). Its standard handles are NUL, and no other handle
    is inherited. Raises ContainmentError when Windows refuses any step."""
    import ctypes
    from ctypes import wintypes as wt
    k32,STARTUPINFOEXW,PROCESS_INFORMATION,SECURITY_ATTRIBUTES=wake_win()
    sa=SECURITY_ATTRIBUTES(ctypes.sizeof(SECURITY_ATTRIBUTES),None,True)
    nul=k32.CreateFileW("NUL",0xC0000000,3,ctypes.byref(sa),3,0,None)  # read+write, shared, OPEN_EXISTING
    if not nul or nul==ctypes.c_void_p(-1).value: raise win_failure("CreateFileW(NUL)")
    try:
        size=ctypes.c_size_t(0); k32.InitializeProcThreadAttributeList(None,2,0,ctypes.byref(size))
        attrs=ctypes.create_string_buffer(size.value)
        if not k32.InitializeProcThreadAttributeList(attrs,2,0,ctypes.byref(size)): raise win_failure("InitializeProcThreadAttributeList")
        try:
            jobs=(wt.HANDLE*1)(job); inherit=(wt.HANDLE*1)(nul)
            for attr,value in ((PROC_THREAD_ATTRIBUTE_JOB_LIST,jobs),(PROC_THREAD_ATTRIBUTE_HANDLE_LIST,inherit)):
                if not k32.UpdateProcThreadAttribute(attrs,0,attr,ctypes.byref(value),ctypes.sizeof(value),None,None):
                    raise win_failure("UpdateProcThreadAttribute")
            si=STARTUPINFOEXW(); si.StartupInfo.cb=ctypes.sizeof(STARTUPINFOEXW); si.StartupInfo.dwFlags=STARTF_USESTDHANDLES
            si.StartupInfo.hStdInput=si.StartupInfo.hStdOutput=si.StartupInfo.hStdError=nul
            si.lpAttributeList=ctypes.cast(attrs,ctypes.c_void_p)
            pi=PROCESS_INFORMATION(); cmd=ctypes.create_unicode_buffer(subprocess.list2cmdline(argv))
            if not k32.CreateProcessW(None,cmd,None,None,True,CREATE_SUSPENDED|CREATE_NO_WINDOW|EXTENDED_STARTUPINFO_PRESENT,
                                      None,None,ctypes.byref(si),ctypes.byref(pi)):
                raise win_failure("CreateProcessW")
        finally: k32.DeleteProcThreadAttributeList(attrs)
    finally: k32.CloseHandle(nul)
    return WinProc(pi.hProcess,pi.hThread,pi.dwProcessId)

def launch_wake(run,argv,cut_at):
    """Start `argv` in a process tree of its own; the caller holds run.lock.
    Windows: created suspended and already inside a kill-on-close job, then
    resumed only if no cut arrived and the cut point has not passed meanwhile;
    otherwise it is ended without having run (WakeLate). Should this process
    end first, its job handle closes and the job ends the tree. POSIX: a new
    session and process group; the process runs from creation, so the creation
    call itself is bounded by the OS, not by the deadline: the dispatcher waits
    for it to return and ends the group right after. A start that fails after
    the process exists ends it before raising."""
    if os.name!="nt":
        run.launch_begun.set()
        try:
            if run.cancel.is_set() or time.monotonic()>=cut_at: raise WakeLate()
            run.proc=subprocess.Popen(argv,start_new_session=True,stdin=subprocess.DEVNULL,stdout=subprocess.DEVNULL,
                                      stderr=subprocess.DEVNULL,close_fds=True)
            run.started=True
            if run.cancel.is_set(): kill_wake_tree(run)
        finally: run.launch_done.set()
        return
    if run.cancel.is_set() or time.monotonic()>=cut_at: raise WakeLate()
    run.job=new_job(kill_on_close=True)
    try:
        run.proc=spawn_in_job(run.job,argv)
        if run.cancel.is_set() or time.monotonic()>=cut_at: raise WakeLate()
        run.proc.resume(); run.started=True
    except BaseException:
        with contextlib.suppress(OSError): kernel32().TerminateJobObject(run.job,1)
        if run.proc is not None: run.proc.close()
        close_handles(run.job); run.job=None; run.done=True
        raise

def kill_wake_tree(run):
    """End every process of the tree; the caller holds run.lock and run is not done."""
    if os.name=="nt":
        if run.job: kernel32().TerminateJobObject(run.job,1)
        return
    with contextlib.suppress(ProcessLookupError,PermissionError): os.killpg(run.proc.pid,signal.SIGKILL)

def end_wake(run):
    """After the leader exited: end what it left behind, then reap and close."""
    with run.lock:
        if run.done: return
        kill_wake_tree(run)
        if os.name!="nt": run.proc.wait()
        else: run.proc.close()
        close_handles(run.job); run.job=None; run.done=True

def cut_wake(run,deadline):
    """The dispatcher's cut: published at once, so nothing starts after it; a
    running tree is ended if the lock comes free before the deadline. A launch
    still holding the lock sees the cut itself when it finishes."""
    run.cancel.set()
    got=run.lock.acquire(timeout=max(0.0,deadline-time.monotonic()))
    if not got and run.launch_begun.is_set():
        # POSIX only: a creation call may be under way, outside any bound. Our
        # cancel was set first, so a worker that had not begun will never
        # launch; one that had begun is waited for (an OS-bounded call) and
        # its group ended (spec N-6). A stalled recheck never extends this.
        run.launch_done.wait(); got=run.lock.acquire()
    if got:
        try:
            if run.started and not run.done: kill_wake_tree(run)
        finally: run.lock.release()

def wake_recheck(w):
    """Re-read what the plan was made from, just before a process starts or a
    NOTIFY_PEER line is printed (no lock held): the same active session, not parked or resumed since, and the
    recipient's binding unchanged. A wake already started is not recalled."""
    try:
        cur=w["mb"].active()
    except (SystemExit,OSError,ValueError): return "skipped:stale"
    s=w["s"]
    if not cur or cur.get("session_id")!=s["session_id"] or cur.get("status")!="active" or resume_count(cur)!=resume_count(s):
        return "skipped:stale"
    rec=read_binding(binding_path(w["mb"],cur,w["to"]))
    why=binding_problem(cur,w["to"],rec)
    if why: return "skipped:"+why
    if rec["generation"]!=w["binding_generation"] or routing_identity(rec["host"],rec)!=w["ident"]: return "skipped:retired"
    return None

@functools.lru_cache(maxsize=None)
def codex_cli():
    """The shared Codex CLI boundary, loaded from this script's own directory
    by path, so no other module of that name on sys.path can stand in for it."""
    import importlib.util
    spec=importlib.util.spec_from_file_location("codex_cli",Path(__file__).resolve().parent/"codex_cli.py")
    mod=importlib.util.module_from_spec(spec); spec.loader.exec_module(mod); return mod

def wake_worker(w,cut_at):
    try: _wake_worker(w,cut_at)
    except BaseException:
        if w["outcome"] is None: w["outcome"]="failed"
        run=w.get("run")
        if run is not None and run.proc is not None:
            with contextlib.suppress(Exception): end_wake(run)

def _wake_worker(w,cut_at):
    cli=codex_cli()
    # A tree that cannot be bounded is never started: without a way to see the
    # leader exit while its group id stays reserved, the cut could hit a
    # recycled group, so the mailbox wake carries the mail instead.
    if not wake_can_bound(): w["outcome"]="failed"; return
    exe=cli.find_on_path("codex",exclude=(str(w["mb"].base.parent),))
    if not exe: w["outcome"]="failed"; return
    argv=cli.queue_cmd(exe,w["thread"],w["hint"]); run=w["run"]
    with run.lock:
        if run.cancel.is_set() or time.monotonic()>=cut_at: w["outcome"]="timeout"; return
        # The last feasible point: after the PATH search, just before the start.
        why=wake_recheck(w)
        if why: w["outcome"]=why; return
        try: launch_wake(run,argv,cut_at)
        except WakeLate: w["outcome"]="timeout"; return
        except (OSError,ValueError,ContainmentError): w["outcome"]="failed"; return
        if run.cancel.is_set(): kill_wake_tree(run)  # a cut that landed during the start
    try:
        if os.name=="nt": run.proc.wait()
        else: os.waitid(os.P_PID,run.proc.pid,os.WEXITED|os.WNOWAIT)
    finally: end_wake(run)
    w["outcome"]="uncertain" if run.cancel.is_set() else ("submitted" if run.proc.returncode==0 else "refused")

def wake_fact(w,outcome):
    return {"msg_id":w["msg_id"],"to":w["to"],"via":w["via"] if outcome in ("submitted","refused","failed","timeout","uncertain","instructed") else "none",
            "trigger":w["trigger"],"binding_generation":w["binding_generation"],"sender_generation":w["sender_generation"],
            "at":now(),"outcome":outcome}

def native_plan(todo,resyncs):
    """One planned wake per (message, recipient) of every native-wake session
    in `todo`, plus the resyncs owed by binding transitions (N-5, N-5a)."""
    plans=[]
    def plan(mb,s,sender,r,mid,hint,trigger,sgen):
        try: _plan(mb,s,sender,r,mid,hint,trigger,sgen)
        except (OSError,ValueError,KeyError,TypeError,AttributeError): pass  # this recipient only
    def _plan(mb,s,sender,r,mid,hint,trigger,sgen):
        via=wake_route(sender,r)
        w={"mb":mb,"s":s,"sender":sender,"to":r,"msg_id":mid,"hint":hint,"trigger":trigger,"via":via,
           "binding_generation":None,"sender_generation":sgen,"thread":None,"outcome":None}
        if via=="localpilot": w["outcome"]="skipped:localpilot"
        elif via=="mailbox": w["outcome"]="skipped:mailbox"
        else:
            rec=read_binding(binding_path(mb,s,r)); why=binding_problem(s,r,rec)
            if why: w["outcome"]="skipped:"+why
            else: w["binding_generation"]=rec["generation"]; w["ident"]=routing_identity(host_of(r),rec); w["thread"]=rec.get("thread_id")
        plans.append(w)
    appended=set()
    for mb,s,m in todo:
        if not native(s): continue
        sender=m["role"]; mid=m.get("msg_id") or f"{sender}:{m['seq']}"
        try: sgen=own_generation(mb,s,sender)
        except OSError: sgen=None
        for r in participants(s):
            if r==sender or not addressed_to(s,m,r): continue
            appended.add((s["session_id"],sender,r))
            if not MSG_ID_RE.fullmatch(mid): continue
            plan(mb,s,sender,r,mid,f"pair: new mail {mid} - run peek","append",sgen)
    for mb,s,sender,gen in resyncs:
        try:
            jp=mb.journal(s,sender); recs=journal_records(jp) if jp.exists() else []
            wp=wakes_path(mb,s,sender); done={(f.get("to"),f.get("sender_generation")) for f in (journal_records(wp) if wp.exists() else []) if f.get("trigger")=="resync"}
        except (OSError,ValueError): continue
        if not recs: continue
        last=recs[-1]; mid=last.get("msg_id") or f"{sender}:{last.get('seq')}"
        if not MSG_ID_RE.fullmatch(mid): continue
        for r in participants(s):
            if r==sender or (s["session_id"],sender,r) in appended or (r,gen) in done: continue
            plan(mb,s,sender,r,mid,f"pair: resync {mid} gen={gen} - run peek","resync",gen)
    return plans

def native_start(plans,deadline):
    cut_at=deadline-WAKE_RESERVE
    for w in plans:
        if w["outcome"] is not None or w["via"]!="codex-queue": continue
        w["run"]=WakeRun()
        try:
            th=threading.Thread(target=wake_worker,args=(w,cut_at),daemon=True); th.start(); w["th"]=th
        except RuntimeError: w["outcome"]="failed"

def emit_line(line):
    """Print `line` on stdout; False when it could not be written. The append
    is already durable, so a closed or broken stdout must not fail the
    command: stdout is then pointed at the null device, so the interpreter's
    final flush cannot fail it either (N-8)."""
    try:
        print(line,flush=True); return True
    except (OSError,ValueError):
        try:
            null=os.open(os.devnull,os.O_WRONLY); os.dup2(null,sys.stdout.fileno()); os.close(null)
        except (OSError,ValueError,AttributeError): pass
        return False

def native_finish(plans,deadline):
    """Wait for the wake workers, cut what is still running at the deadline
    minus the reserve, then record every planned wake in its sender's facts."""
    live=[w for w in plans if w.get("th")]
    cut_at=deadline-WAKE_RESERVE
    for w in live: w["th"].join(max(0.0,cut_at-time.monotonic()))
    late=[w for w in live if w["th"].is_alive()]
    for w in late: w["run"].cancel.set()  # every run learns of the cut before any lock wait
    for w in late: cut_wake(w["run"],deadline)
    for w in live: w["th"].join(max(0.0,deadline-time.monotonic()))
    # A Claude recipient is woken by the sending model, told once here, after
    # the append committed and with no lock held (N-5); the plan is re-read
    # first, so a binding retired meanwhile is never named.
    for w in plans:
        if w["via"]!="claude-sendmessage" or w["outcome"] is not None: continue
        w["outcome"]=wake_recheck(w)
        if w["outcome"] is None:
            w["outcome"]="instructed" if emit_line(f'NOTIFY_PEER target={w["ident"]["session_name"]} text="{w["hint"]}"') else "failed"
    by_sender={}
    for w in plans:
        outcome=w["outcome"] if not (w.get("th") and w["th"].is_alive()) else "uncertain"
        by_sender.setdefault((id(w["mb"]),w["s"]["session_id"],w["sender"]),(w["mb"],w["s"],w["sender"],[]))[3].append(wake_fact(w,outcome or "failed"))
    for mb,s,sender,facts in by_sender.values():
        try:
            with mb.role_locked(s,sender,closed_ok=True):
                for f in facts: append_fact(wakes_path(mb,s,sender),f)
        except (OSError,ValueError,SystemExit): continue

def endpoint_lines(mb,s):
    out=[]
    for r in participants(s):
        ep=readj(mb.endpoint(s,r))
        if not ep: continue
        if not ep.get("active"): out.append(f"ENDPOINT {r} unregistered generation={ep.get('generation')}"); continue
        exp=ep.get("expires_at"); gone=bool(exp) and parse_ts(exp)<=time.time()
        out.append(f"ENDPOINT {r} transport={ep.get('transport')} generation={ep.get('generation')} expires={exp or '-'}"+(" EXPIRED" if gone else ""))
    return out

def unit_label(work_unit,unit_id):
    """`slug#ordinal`, or just the slug for a session predating `unit_id`.

    Sessions created before the field existed have none, and printing `#?` for
    them is noise about something that was never missing. Surfaced by this
    skill's own pairing, which had been running since before the change."""
    if not work_unit: return ""
    o=(unit_id or "").split("-")[0]
    return f"{work_unit}#{o}" if o else work_unit

def status(a):
    mb=MB(root(a.repo)); s=mb.active()
    if not s or s.get("status")=="parked":
        print("NO_ACTIVE_SESSION"); _print_parked(mb)
        if hasattr(a,"anchor_source"): print(anchor_line(a))
        return 1
    done=len(s.get("units") or [])
    unit=unit_label(s.get("work_unit"),s.get("unit_id")) + (f" ({done} closed)" if done else "")
    print(f"SESSION {s['session_id']} status={s['status']} phase={s['phase']} driver={s['driver']} owner={s['owner']} work={unit}")
    if snapshot_on(s):
        rv=s.get("review")
        print("REVIEW_SNAPSHOT on"+(f" request={rv['request']} digest={rv['digest']}" if rv else ""))
    if (s.get("vcs") or mailbox_vcs(root(a.repo)))=="none": print(f"VCS none base={s.get('base_head')}")
    for c in (s.get("companions") or []): print(companion_line(c))
    for c in (s.get("absent_companions") or []): print(absent_line(c))
    for u in (s.get("units") or []): print(f"CLOSED_UNIT {unit_label(u.get('work_unit'),u.get('unit_id'))} closed_at={u.get('closed_at')} head={u.get('closed_head')}")
    # Only where it can differ from the historic rule: with one peer, that
    # peer is always the required reviewer and the line would be noise.
    if len(participants(s))>2:
        print(authority_line(s["owner"],authority(s)))
        for r,pz in sorted(pauses(s).items()): print(pause_line(s,r,pz))
        if override_applies(s):
            o=s["pause_override"]; print(f"PAUSE_OVERRIDE owner={o.get('role')} actor={o.get('actor')} at={o.get('at')} reason={o.get('reason')}")
    mm=build_mismatch(builds(mb,s))
    if mm: print(mm)
    for r in participants(s):
        h=readj(mb.health(s,r),{}) or {}; print(f"{r}: {h.get('status','unknown')} updated={h.get('updated_at','unknown')} resume_at={h.get('resume_at') or '-'}")
    # Damage is reported, never skipped in silence: readers ignore an invalid
    # journal line, so this is the one place it becomes visible.
    for r in participants(s):
        jp=mb.journal(s,r)
        for n in (journal_invalid(jp) if jp.exists() else []): print(f"JOURNAL_INVALID {r} line={n}")
    for line in endpoint_lines(mb,s): print(line)
    for line in wake_lines(mb,s,mb.repo): print(line)
    caps=",".join(f"{r}:{'+'.join(v)}" for r,v in sorted((s.get("caps") or {}).items())) or "-"
    if schema(s)==1:
        un=" ".join(f"{r}=#{x[0]}..#{x[1]}" for r in participants(s) for x in [unacked_range(mb,s,r)] if x)
    else:
        un=" ".join(f"{r}=" + ",".join(f"{snd}:{a}..{snd}:{b}" for snd,a,b in u)
                    for r in participants(s) for u in [unacked_v2(mb,s,r)] if u)
    print(f"DELIVERY mode={delivery(s)} caps={caps}"+(f" unacked {un}" if un else ""))
    for line in usage_lines(s): print(line)
    if schema(s)==2 and len(participants(s))>2:
        for mid,e in sorted(waiting_map(s).items()):
            print(f"WAITING {mid} {e.get('kind')} from={e.get('from')} pending={','.join(e.get('pending') or []) or '-'} "
                  f"answered={','.join(e.get('answered_by') or []) or '-'}")
    _print_parked(mb)
    if hasattr(a,"anchor_source"): print(anchor_line(a))
    return 0

def _print_parked(mb):
    parked=parked_sessions(mb)
    for k,v in parked.items(): print(f"PARKED {k} work={v['work_unit']} from={v.get('parked_from')} parked_at={v.get('parked_at')}")

def guard(a):
    """May this role write, and — with `--path` — may it write *there*?

    Without `--path` this answers only about the session's own working tree, as
    it always has. With one it also covers a declared companion, so the sibling
    write is governed by a mechanism rather than by a promise. Every denial is
    exit 4; the stderr line says which of the three reasons applied."""
    repo=root(a.repo)
    mb=MB(repo)
    ack_first(mb,a)
    s=require(mb,a.role,allow_paused=True)
    # A paused session admits the owner only under the user's override (T-7).
    if (s.get("status")!="active" and not override_applies(s)) or s.get("owner")!=a.role or s.get("handoff"):
        print(f"WRITE_DENIED status={s.get('status')} owner={s.get('owner')} handoff={'yes' if s.get('handoff') else 'no'}",file=sys.stderr); return 4
    if snapshot_on(s) and s.get("review"): print(review_pending_line(s),file=sys.stderr)
    if not a.path: return 0
    q=Path(a.path)
    q=(q if q.is_absolute() else (Path.cwd()/q)).resolve()
    if q==repo or repo in q.parents: return 0
    c,rel=companion_of(s,q)
    if not c:
        print(f"WRITE_DENIED reason=outside-session-scope path={q}\n"
              f"  the session owns {repo}; a sibling repository is evidence, not workspace,\n"
              f"  unless it is declared in {COMPANION_FILE} and the session was started after that",file=sys.stderr); return 4
    if not glob_match(c["write"],rel):
        print(f"WRITE_DENIED reason=outside-companion-scope companion={c['name']} path={rel}\n"
              f"  declared write scope: {', '.join(c['write'])}",file=sys.stderr); return 4
    return 0

def resolve_head(repo,mode=None):
    """The current commit, or "UNBORN" when there are no commits yet.

    `git rev-parse HEAD` on an empty repository prints the literal string "HEAD"
    to stdout and reports the failure only on stderr, so a plain `or "UNBORN"`
    fallback never fired and every consumer got "HEAD" as if it were a commit.
    `--verify` makes the failure show up where it can be seen.

    In no-VCS mode the same slot carries a `T:`-prefixed content digest of the
    whole tree. The prefix is not decoration: it keeps a tree digest from ever
    being read as, or compared against, an abbreviated commit id."""
    if (mode or mailbox_vcs(repo))=="none": return tree_digest(scan_tree(repo))
    return git(repo,"rev-parse","--verify","--quiet","HEAD",check=False).strip() or "UNBORN"

def snap_rows(repo,mode=None):
    """One scan, used for both the digest and the manifest written beside it.

    `snap` and `write_manifest` each used to scan, so a file that landed between
    the two calls left `base_head` describing one state and the stored base
    manifest another. Nothing detects that afterwards: `changed_paths` compares
    against the manifest while every boundary check compares the digest, so work
    that arrived during the boundary is silently absent from the review set. The
    rows are the single source both are derived from.

    Returns `(snapshot, rows)`, with `rows` None in Git mode."""
    if (mode or mailbox_vcs(repo))=="none":
        rows=scan_tree(repo)
        return {"head":tree_digest(rows),"status":[]},rows
    return snap(repo,"git"),None

def snap(repo,mode=None):
    """The state a handoff, a park, or a unit boundary is pinned to.

    No-VCS mode leaves `status` empty rather than inventing entries for it: Git's
    porcelain lines describe a tree against an index and a commit, and neither
    exists here. Nothing is lost, because the head digest is already content-
    derived over every file — what Git splits across a commit id and a dirty
    list, this carries in one value."""
    if (mode or mailbox_vcs(repo))=="none": return {"head":tree_digest(scan_tree(repo)),"status":[]}
    return {"head":resolve_head(repo,"git"),"status":git(repo,"status","--porcelain=v1","--untracked-files=all",check=False).splitlines()}
def handoff_offer(a):
    repo=root(a.repo); mb=MB(repo)
    with Lock(mb.lock):
        s=require(mb,a.role)
        if s["owner"]!=a.role: raise SystemExit("only owner may offer handoff")
        if standby_on(s): raise SystemExit(STANDBY_REFUSED)
        others=[r for r in participants(s) if r!=a.role]
        to=getattr(a,"to",None)
        if to is None:
            if len(others)!=1: raise SystemExit(f"handoff-offer needs --to <participant> with {len(participants(s))} participants")
            to=others[0]
        elif to not in others:
            raise SystemExit(f"--to {to} is not another participant (participants: {', '.join(participants(s))})")
        handoff_authority(s,to)          # refused here, before anything is pinned
        # Companions are pinned alongside the anchor tree: the incoming owner
        # accepts a state, and a plan record that moved between offer and accept
        # is as much a changed state as a moved HEAD.
        q=snap(repo); cq=[{"name":c["name"],**snap(Path(c["root"]),c.get("vcs"))} for c in (s.get("companions") or [])]
        # offer_id (U-6, 1.1): an offer, a decline and a new offer in one unit
        # share an epoch, so only this tells two offers apart.
        ep=int(s["ownership_epoch"])+1; oid=secrets.token_hex(8)
        s["handoff"]={"epoch":ep,"from":a.role,"to":to,"offer_id":oid,**q,"companions":cq,"offered_at":now()}; s["updated_at"]=now(); mb.save(s)
    multi=len(others)>1
    mb.post(a.role,"HANDOFF_OFFER",f"epoch={ep} to={to} head={q['head']} dirty={len(q['status'])}",True,
            to=to if multi else None,internal=True,extra={"offer_id":oid}); print(f"HANDOFF_OFFERED epoch={ep} to={to}"); return 0
def handoff_accept(a):
    repo=root(a.repo); mb=MB(repo)
    with Lock(mb.lock):
        s=require(mb,a.role); o=s.get("handoff")
        if not o or o.get("to")!=a.role: raise SystemExit("no handoff offered to this role")
        q=snap(repo)
        if q["head"]!=o["head"] or q["status"]!=o["status"]: raise SystemExit("working tree changed since handoff offer; user must resolve ownership")
        for c in (s.get("companions") or []):
            was=next((x for x in (o.get("companions") or []) if x.get("name")==c["name"]),None)
            # A companion absent from the offer means the offer predates it.
            # Refuse rather than accept blind: the two roles would otherwise
            # disagree about what was handed over.
            if not was: raise SystemExit(f"companion {c['name']} was not pinned by this handoff offer; re-offer before accepting")
            live=snap(Path(c["root"]),c.get("vcs"))
            if live["head"]!=was["head"] or live["status"]!=was["status"]:
                raise SystemExit(f"companion {c['name']} changed since handoff offer; user must resolve ownership")
        # The owner and the reviewer sets change in this one write, and every
        # participant's review standing ends with it: a verdict answered the
        # previous owner's work, and ownership can come back to that owner
        # with the tree rewritten in between.
        if schema(s)==2: s["authority"]=handoff_authority(s,a.role); invalidate(mb,s)
        s["owner"]=a.role; s["ownership_epoch"]=o["epoch"]; s["handoff"]=None; s["waiting"]=None; s.pop("review",None); settle_status(s); s["updated_at"]=now(); mb.save(s)
    multi=len(participants(s))>2
    mb.post(a.role,"HANDOFF_ACCEPT",f"epoch={o['epoch']} head={o['head']}",broadcast=multi,internal=True,
            extra={"actor":getattr(a,"actor",None)}); print(f"HANDOFF_ACCEPTED epoch={o['epoch']} owner={a.role}"); return 0

def add_event(s,event,role,actor=None,handoff=None):
    """Append a session event (S-8) to the record `s`, which the caller then
    saves in the same rewrite as the transition it records. Append-only."""
    e={"at":now(),"event":event,"role":role}
    if actor: e["actor"]=actor
    if handoff is not None: e["handoff"]=handoff
    s["events"]=list(s.get("events") or [])+[e]

def handoff_end(a,how):
    """handoff-decline (U-6a) and handoff-withdraw (U-6b): clear a pending
    handoff, recording the event in the same rewrite, then post the note."""
    mb=MB(root(a.repo)); actor=getattr(a,"actor",None)
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True); o=s.get("handoff")
        if not o: raise SystemExit("NO_PENDING_HANDOFF: there is no pending handoff")
        if how=="declined" and o.get("to")!=a.role:
            raise SystemExit(f"NOT_THE_HANDOFF_RECIPIENT: only {o.get('to')} may decline this handoff")
        if how=="withdrawn" and o.get("from")!=a.role:
            raise SystemExit(f"NOT_THE_HANDOFF_OFFERER: only {o.get('from')} may withdraw this handoff")
        ident={"session_id":s["session_id"],"unit_id":s.get("unit_id"),"epoch":o.get("epoch"),
               "from":o.get("from"),"to":o.get("to"),"offer_id":o.get("offer_id")}
        s["handoff"]=None; add_event(s,f"handoff_{how}",a.role,actor,ident); s["updated_at"]=now(); mb.save(s)
    # The durable point is behind us: everything below reports, never undoes,
    # and nothing below may escape as an ordinary failure (U-6a).
    word={"declined":"HANDOFF_DECLINED","withdrawn":"HANDOFF_WITHDRAWN"}[how]
    oid=ident["offer_id"]
    if oid is None: suffix=" (offer post not checked)"
    else:
        try:
            j=mb.journal(s,ident["from"])
            offers=[m for m in journal_records(j) if m.get("kind")=="HANDOFF_OFFER" and m.get("offer_id")==oid] if j.exists() else []
            suffix="" if offers else " (offer post missing)"
        except (Exception,SystemExit):
            # An offerer's journal that cannot be read, or holds a record this
            # build refuses (check_protocol exits), says nothing either way.
            suffix=" (offer post not checked)"
    body=f"{word} epoch={ident['epoch']} from={ident['from']} to={ident['to']} offer={oid or '-'}{suffix}"
    other=ident["from"] if how=="declined" else ident["to"]
    multi=len(participants(s))>2
    try:
        # Pinned to the session and unit the handoff belonged to: a session or
        # unit that moved since the transition never receives this note.
        mb.post(a.role,"NOTE",body,to=other if multi else None,internal=True,
                expect_sid=ident["session_id"],expect_unit=ident["unit_id"],
                extra={"handoff":{how:ident},"actor":actor})
    except SystemExit as e:
        if e.code==6: raise          # the note is appended (M-7); only its bookkeeping is not
        note_missing(word,how,ident)
    except Exception:
        # Anything before the append (MB.post maps a failure after it to exit 6).
        note_missing(word,how,ident)
    print(f"{word} epoch={ident['epoch']} offer={oid or '-'}"); return 0

def note_missing(word,how,ident):
    print(f"{word}_NOTE_MISSING epoch={ident['epoch']}: the handoff is {how}; its note did not post. "
          f"Do not {'decline' if how=='declined' else 'withdraw'} it again.",file=sys.stderr)
    raise SystemExit(7)

def handoff_decline(a): return handoff_end(a,"declined")
def handoff_withdraw(a): return handoff_end(a,"withdrawn")

def phase(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role); s["phase"]=a.phase; s["updated_at"]=now(); mb.save(s)
    return 0

# Kinds that take a position the owner must not close over, plus anything still
# awaiting an explicit reply. Selected positively and grounded in meanings the
# protocol already defines, rather than an invented skip-list: SKILL.md calls
# STOP blocking and NOTE/STEER explicitly non-blocking, ESCALATE is unresolved
# disagreement, CHALLENGE is a design objection, and an outstanding expect_reply
# is an open question. Letting a NOTE veto a close would contradict the same
# document that tells a navigator to send one.
DECISION_KINDS={"VERDICT","STOP","ESCALATE","CHALLENGE"}

def latest_decision(mb,s,role):
    """The peer's most recent message that takes a position on the work."""
    p=mb.journal(s,role); last={}
    if not p.exists(): return last
    for m in journal_records(p):
        if m.get("kind") in DECISION_KINDS or m.get("expect_reply"): last=m
    return last

# Strict sign-off (spec M-6a) counts tokens on a VERDICT's header line; it does
# not parse the whole documented grammar. Every rule is a character rule, never
# a language's Unicode notion of a line or a space, so no two implementations
# can disagree about whether a unit may close: the header ends at the first LF
# (one CR before it is dropped), tokens are split on runs of SPACE and TAB only,
# and values are ASCII digits compared by their characters.
SIGNOFF_SPACE=re.compile(r"[ \t]+")
SIGNOFF_DIGITS=re.compile(r"[0-9]+")
SIGNOFF_KEYS=("round","blocking","important")
# Control names are matched with ASCII A-Z folded to a-z and nothing else:
# str.lower() also folds, for example, KELVIN SIGN (U+212A) to `k`, so a
# Unicode-aware fold elsewhere could disagree about which token is a control.
SIGNOFF_FOLD=str.maketrans(string.ascii_uppercase,string.ascii_lowercase)
STRICT_SIGNOFF=("strict sign-off needs a VERDICT whose first line starts `AGREE round=<n>` with n above zero, "
                "names round=, blocking= and important= at most once each with ASCII-digit values, and gives blocking=0 if any")

def signoff_policy(s):
    """`strict` when the record claims strict sign-off either way (signoff=strict,
    or requiring strict-signoff), else `legacy`. check_session has already
    refused a claim the record cannot protect; reading any claim as strict
    keeps a path that did not ask it on M-6a, never on the prefix rule."""
    return "strict" if s.get("signoff")=="strict" or "strict-signoff" in (s.get("requires") or []) else "legacy"

def strict_header(body):
    """A VERDICT body's header (M-6a): the text before its first LF, less one
    CR right before that LF. No other character ends it."""
    h=body.split("\n",1)[0]
    return h[:-1] if h.endswith("\r") else h

def strict_problem(header):
    """Why `header`, a VERDICT's header line, is not a strict AGREE (M-6a), or None.

    Tokens are the runs between SPACE and TAB characters. Token 1 is `AGREE`
    and token 2 `round=<n>`. A later token is a control token when the text
    before its first `=`, with only ASCII A-Z folded, is round, blocking or
    important. A control token must be written in lowercase, appear once, and
    have a value of ASCII digits; every other token is prose. Leading zeros
    compare by value: round=01 is round 1 and blocking=00 is zero, but
    round=0 and round=00 are not a round."""
    toks=[t for t in SIGNOFF_SPACE.split(header) if t]
    if not toks or toks[0]!="AGREE": return "it does not start with AGREE"
    if len(toks)<2 or not toks[1].startswith("round="): return "its second token is not round=<n>"
    seen={}
    for t in toks[1:]:
        k,eq,v=t.partition("=")
        if not eq or k.translate(SIGNOFF_FOLD) not in SIGNOFF_KEYS: continue
        if k not in SIGNOFF_KEYS: return f"{t}: control names are lowercase"
        if k in seen: return f"{k}= appears twice"
        if not SIGNOFF_DIGITS.fullmatch(v): return f"{t} has no ASCII-digit value"
        seen[k]=v
    if not seen["round"].strip("0"): return f"round={seen['round']} is not above zero"
    if seen.get("blocking","0").strip("0"): return f"blocking={seen['blocking']} reports a blocker"
    return None

def agreement_problem(s,m):
    """Why message `m` does not sign off the unit in session `s`, or None.

    The one definition of an agreement, read for a pair's latest decision
    (U-3a) and for each required reviewer's standing decision (U-3b). A legacy
    session (`--signoff legacy`, or one started before 1.3) keeps M-6 exactly
    as it was: any VERDICT whose first line starts `AGREE `. A strict session
    reads M-6a, so a contradictory or free-text AGREE never closes a unit."""
    if signoff_policy(s)=="legacy":
        first=(m.get("body") or "").splitlines()[0] if m.get("body") else ""
        return None if m.get("kind")=="VERDICT" and first.startswith("AGREE ") else "it is not an AGREE verdict"
    if m.get("kind")!="VERDICT": return "it is not a VERDICT"
    return strict_problem(strict_header(str(m.get("body") or "")))

def decision_text(m):
    """A decision as a refusal names it: kind, seq and its header line."""
    return f"{m.get('kind')} #{m.get('seq')} \"{strict_header(str(m.get('body') or ''))}\""

# ---- Artifacts (spec §4a, R-1..R-8) ----------------------------------------
ARTIFACT_TYPES={"review-pack","plan","design","document","dataset","summary"}
ART_MAX_FILES=64; ART_MAX_FILE=16*1024*1024; ART_MAX_TOTAL=64*1024*1024; ART_MAX_REFS=16
ART_ID=re.compile(r"[0-9a-f]{64}")

def art_lines(m):
    """R-5: a message's attached artifacts, one line each after its body."""
    refs=m.get("artifacts")
    if not isinstance(refs,list): return ""
    return "".join(f"\nARTIFACT {r.get('id')} type={r.get('type')}" for r in refs if isinstance(r,dict))

def canon(obj):
    """R-1's canonical bytes: keys sorted, compact, UTF-8, J-2's escapes, one
    trailing newline. The artifact id is the SHA-256 of exactly these bytes."""
    line=json.dumps(obj,ensure_ascii=False,sort_keys=True,separators=(",",":"))
    for raw,esc in RAW_BREAKS.items(): line=line.replace(raw,esc)
    return (line+"\n").encode("utf-8")

def intake_path_problem(rel):
    """Why `rel` may not be taken into an artifact, or None."""
    if not rel or rel.startswith(("/","\\")) or re.match(r"^[A-Za-z]:",rel): return "is not a relative path"
    parts=rel.replace("\\","/").split("/")
    if any(x in ("",".","..") for x in parts): return "is not a plain relative path"
    if parts[0].lower().rstrip(". ") in (".git",PAIR_DIR): return "is inside .git or the mailbox"
    return None

def pinned_read(tree_root,rel,limit):
    """R-3: read one file through one pinned handle, or refuse. The path and
    every ancestor are checked before and after, and the handle is matched to
    the path, so a swap to a link or another file is caught."""
    why=intake_path_problem(rel)
    if why: raise SystemExit(f"INTAKE_REFUSED {rel}: {why}")
    parts=rel.replace("\\","/").split("/")
    chain=[Path(tree_root).joinpath(*parts[:i]) for i in range(1,len(parts)+1)]
    def look():
        out=[]
        for q in chain:
            if reparse(q): raise SystemExit(f"INTAKE_REFUSED {rel}: {q.name} is a link or reparse point")
            try: out.append(os.lstat(q))
            except FileNotFoundError: raise SystemExit(f"INTAKE_REFUSED {rel}: no such file")
        return out
    before=look()
    if any(not stat.S_ISDIR(st.st_mode) for st in before[:-1]) or not stat.S_ISREG(before[-1].st_mode):
        raise SystemExit(f"INTAKE_REFUSED {rel}: not a regular file")
    if before[-1].st_size>limit: raise SystemExit(f"INTAKE_REFUSED {rel}: larger than {limit} bytes")
    fd=os.open(chain[-1],os.O_RDONLY|getattr(os,"O_BINARY",0)|getattr(os,"O_NOFOLLOW",0))
    try:
        fs=os.fstat(fd)
        if (fs.st_dev,fs.st_ino)!=(before[-1].st_dev,before[-1].st_ino):
            raise SystemExit(f"INTAKE_CHANGED {rel}; nothing stored")
        chunks=[]; got=0
        while True:
            b=os.read(fd,1<<20)
            if not b: break
            got+=len(b); chunks.append(b)
            if got>limit: raise SystemExit(f"INTAKE_REFUSED {rel}: larger than {limit} bytes")
    finally: os.close(fd)
    data=b"".join(chunks)
    after=look()
    key=lambda st:(st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns)
    if [key(x) for x in before]!=[key(x) for x in after] or len(data)!=before[-1].st_size:
        raise SystemExit(f"INTAKE_CHANGED {rel}; nothing stored")
    return data

def art_dir(mb,s): return mb.sd(s)/"artifacts"

def usage_lines(s):
    groups={}
    for r in s.get("usage") or []:
        key=(r["role"],r["unit_id"],r["source"],r.get("activity"))
        g=groups.setdefault(key,{"tokens":0,"cost":0,"known":0,"reports":0,"limit":None})
        g["tokens"]+=sum(r[k] for k in ("input_tokens","output_tokens","cache_creation_input_tokens","cache_read_input_tokens"))
        g["reports"]+=1
        if r.get("cost_microusd") is not None: g["cost"]+=r["cost_microusd"]; g["known"]+=1
        if r.get("limit_percent") is not None: g["limit"]=r["limit_percent"]
    return [f"USAGE role={role} unit={unit} source={source}{f' activity={act}' if act else ''} tokens={g['tokens']} "
            f"cost_microusd={g['cost'] if g['known'] else 'unknown'} cost_coverage={g['known']}/{g['reports']} "
            f"limit_percent={g['limit'] if g['limit'] is not None else 'unknown'} reports={g['reports']} coverage=partial"
            for (role,unit,source,act),g in sorted(groups.items(),key=lambda kv:tuple(x or "" for x in kv[0]))]

def usage(a):
    mb=MB(root(a.repo))
    if not a.report_id:
        s=named_or_active(mb,a.session)
        print("\n".join(usage_lines(s)) or "USAGE coverage=none"); return 0
    if not a.role or a.session: raise SystemExit("usage recording needs --role and the active session")
    if not re.fullmatch(r"[A-Za-z0-9_.:-]{1,128}",a.report_id): raise SystemExit("invalid report id")
    fields=("input_tokens","output_tokens","cache_creation_input_tokens","cache_read_input_tokens","cost_microusd")
    vals={k:getattr(a,k) for k in fields}
    if any(v is not None and (v<0 or v>2**64-1) for v in vals.values()): raise SystemExit("usage counts must be uint64")
    if a.limit_percent is not None and not 0<=a.limit_percent<=100: raise SystemExit("limit percent must be 0..100")
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True)
        if (a.expect_session and a.expect_session!=s["session_id"]) or (a.expect_unit is not None and a.expect_unit!=(s.get("unit_id") or "")):
            raise SystemExit(f"USAGE_DESTINATION_CHANGED session={s['session_id']} unit={s.get('unit_id')}")
        rec={"role":a.role,"unit_id":s.get("unit_id"),"report_id":a.report_id,"source":"reported",**vals,"limit_percent":a.limit_percent}
        if a.activity: rec["activity"]=a.activity
        rows=list(s.get("usage") or [])
        old=next((r for r in rows if r["role"]==a.role and r["report_id"]==a.report_id),None)
        if old:
            if {k:v for k,v in old.items() if k!="at"}!=rec: raise SystemExit("usage report id reused with different content")
        else:
            rows.append({**rec,"at":now()}); s["usage"]=rows; s["updated_at"]=now(); mb.save(s)
    print(f"USAGE_RECORDED role={a.role} report_id={a.report_id}"); return 0

def healthy(mb,s,role):
    return role not in pauses(s) and (readj(mb.health(s,role),{}) or {}).get("status")=="ready"

def takeover_authorize(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role); au=authority(s)
        if standby_on(s): raise SystemExit(STANDBY_REFUSED)
        if schema(s)!=2: raise SystemExit("takeover needs a three-party session with an independent reviewer")
        if not healthy(mb,s,a.role): raise SystemExit("only a healthy duty holder may authorize")
        if a.to not in participants(s) or a.to==a.role or not healthy(mb,s,a.to): raise SystemExit("successor must be another healthy participant")
        if (a.duty=="owner" and au["owner"]!=a.role) or (a.duty=="reviewer" and a.role not in au["required_reviewers"]):
            raise SystemExit("role does not hold that duty")
        if a.duty=="reviewer" and a.to not in au["advisers"]: raise SystemExit("reviewer successor must be an adviser")
        rows=[x for x in s.get("takeover_authorizations") or [] if not (x["from"]==a.role and x["duty"]==a.duty)]
        if not a.revoke:
            rows.append({"from":a.role,"to":a.to,"duty":a.duty,"session_id":s["session_id"],
                         "unit_id":s.get("unit_id"),"epoch":s["ownership_epoch"],"at":now()})
        s["takeover_authorizations"]=rows
        s["requires"]=sorted(set(s.get("requires") or [])|{"quota-takeover"})
        add_event(s,"takeover-revoked" if a.revoke else "takeover-authorized",a.role,handoff={"to":a.to,"duty":a.duty})
        s["updated_at"]=now(); mb.save(s)
    print(f"TAKEOVER_{'REVOKED' if a.revoke else 'AUTHORIZED'} from={a.role} to={a.to} duty={a.duty}"); return 0

def takeover(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True); au=authority(s)
        if standby_on(s): raise SystemExit(STANDBY_REFUSED)
        auth=next((x for x in s.get("takeover_authorizations") or [] if x["from"]==a.from_role and x["to"]==a.role and x["duty"]==a.duty),None)
        if not auth or (auth["session_id"],auth["unit_id"],auth["epoch"])!=(s["session_id"],s.get("unit_id"),s["ownership_epoch"]):
            raise SystemExit("no current authorization for this takeover")
        if schema(s)!=2 or s.get("handoff") or a.from_role not in pauses(s) or not healthy(mb,s,a.role):
            raise SystemExit("takeover needs a paused holder, healthy successor and no pending handoff")
        if a.duty=="owner":
            if au["owner"]!=a.from_role: raise SystemExit("authorized holder no longer owns the unit")
            new=handoff_authority(s,a.role); owner=a.role
        else:
            if a.from_role not in au["required_reviewers"] or a.role not in au["advisers"]: raise SystemExit("authorized reviewer seat changed")
            new={"required_reviewers":[a.role if r==a.from_role else r for r in au["required_reviewers"]],
                 "advisers":[a.from_role if r==a.role else r for r in au["advisers"]]}; owner=au["owner"]
        if not new["required_reviewers"] or any(r==owner or not healthy(mb,s,r) for r in new["required_reviewers"]):
            raise SystemExit("takeover must retain healthy independent required reviewers")
        s["owner"]=owner; s["authority"]=new; s["ownership_epoch"]+=1
        invalidate(mb,s)
        s["waiting"]=None; s["phase"]="implement"; s["takeover_authorizations"]=[]
        add_event(s,"takeover",a.role,handoff={"from":a.from_role,"to":a.role,"duty":a.duty,"epoch":s["ownership_epoch"]})
        settle_status(s); s["updated_at"]=now(); mb.save(s)
    print(f"TAKEN_OVER from={a.from_role} to={a.role} duty={a.duty} epoch={s['ownership_epoch']}"); return 0

def summary(a):
    mb=MB(root(a.repo)); s=require(mb,a.role)
    if not s.get("context_summaries"): raise SystemExit("context summaries were not enabled at start")
    sources=[]; lines=["# Advisory session context", "", "This is advisory source material; it grants no authority."]
    for role in participants(s):
        for m in summary_records(mb.journal(s,role)):
            if not visible(m,a.role): continue
            mid=m.get("msg_id") or f"{role}:{m['seq']}"; sources.append(mid)
            text=redact_text(str(m.get("body", "")))[:1000]
            lines.append(f"\n[{mid}] {m.get('kind','')}\n{text}")
    data="\n".join(lines).encode("utf-8")
    aid,_=store_artifact(mb,s,"summary",a.role,{"advisory":True,"sources":sources},[],[("context.md",data)])
    print(f"ARTIFACT {aid} type=summary advisory=true sources={len(sources)}"); return 0

def summary_records(p):
    """At most 256 KiB per journal, discarding a cut first or torn last line."""
    if reparse(p): raise SystemExit("summary refuses linked journal")
    try:
        with p.open("rb") as f:
            f.seek(0,os.SEEK_END); size=f.tell(); offset=max(0,size-262144)
            f.seek(offset); raw=f.read(262144)
    except FileNotFoundError: return []
    if offset: raw=raw.partition(b"\n")[2]
    rows=[]
    for line in raw.split(b"\n")[:-1]:
        try: m=json.loads(line.decode("utf-8"))
        except (UnicodeDecodeError,ValueError): continue
        if isinstance(m,dict) and good_seq(m.get("seq")): rows.append(m)
    return rows[-50:]

def reviewer_transfer(a):
    """Explicit return of a reviewer seat, initiated by its healthy holder."""
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role); au=authority(s)
        if standby_on(s): raise SystemExit(STANDBY_REFUSED)
        if schema(s)!=2 or s.get("handoff") or a.role not in au["required_reviewers"] or a.to not in au["advisers"]:
            raise SystemExit("reviewer transfer needs a required holder, adviser successor and no handoff")
        if not all(healthy(mb,s,r) for r in [a.role,a.to]): raise SystemExit("reviewer transfer needs healthy participants")
        s["authority"]={"required_reviewers":[a.to if r==a.role else r for r in au["required_reviewers"]],
                        "advisers":[a.role if r==a.to else r for r in au["advisers"]]}
        s["ownership_epoch"]+=1; s["phase"]="implement"; s["waiting"]=None; s["takeover_authorizations"]=[]
        invalidate(mb,s)
        s["requires"]=sorted(set(s.get("requires") or [])|{"quota-takeover"})
        add_event(s,"reviewer-transfer",a.role,handoff={"from":a.role,"to":a.to,"duty":"reviewer","epoch":s["ownership_epoch"]})
        s["updated_at"]=now(); mb.save(s)
    print(f"REVIEWER_TRANSFERRED from={a.role} to={a.to} epoch={s['ownership_epoch']}"); return 0

# --- standby seat ---------------------------------------------------------------
#
# A session started with --standby has one reviewer seat and a pool of two or
# three participants who can hold it, in participant order. A standby receives
# no mail, so it needs no waiter and spends no quota until it holds the seat.
# The seat moves only by quota: a pause recorded for the holder moves it to the
# first healthy standby, and a standby whose pause clears while the holder is
# paused takes it. `start` fixed that standing authorization among the pool,
# so no single-use row is consumed (spec T-6).

STANDBY="standby-seat"
STANDBY_PROTOCOL="1.6"
POOL="standby-pool"
HOST_AGY="host-agy"
POOL_PROTOCOL="1.7"
QUOTA_LIMIT=99
STANDBY_REFUSED="ownership and the reviewer seat move only by quota in a standby-seat session; the owner keeps the unit"

def standby_on(s): return STANDBY in (s.get("requires") or [])

def session_protocol(s):
    """The version a session and each writer's first record carry (V-2)."""
    if CHANGE in (s.get("requires") or []): return CHANGE_PROTOCOL
    if set(s.get("requires") or [])&{POOL,HOST_AGY}: return POOL_PROTOCOL
    return STANDBY_PROTOCOL if standby_on(s) else NATIVE_PROTOCOL if native(s) else PROTOCOL

def seat_pool(s):
    """The seat holder and the standbys; nobody outside a standby-seat session."""
    if not standby_on(s): return []
    au=authority(s); return au["required_reviewers"]+au["standby"]

def seat_gate(s,m,role):
    """How mail visible to `role` is treated: `deliver`; `skip`, addressed
    before the role's current stint in the seat and never delivered; or
    `hold`, while the role is on standby. A message's `epoch` is the one its
    post was addressed under, so neither a late append nor a crash before
    `latest` was written lets older mail through."""
    if role not in seat_pool(s): return "deliver"
    if int(m.get("epoch") or 0)<int((s.get("seat_since") or {}).get(role) or 0): return "skip"
    return "hold" if role in authority(s)["standby"] else "deliver"

def seat_reset(mb,s):
    """What every seat transition does: a new epoch, review standing and waits
    reset, and the owner's override lapses."""
    s["ownership_epoch"]=int(s["ownership_epoch"])+1
    invalidate(mb,s)
    s["waiting"]=None; s.pop("review",None); s.pop("pause_override",None)

def seat_move(mb,s,to,why,by):
    au=authority(s); frm=au["required_reviewers"][0]; pool=set(seat_pool(s))
    s["authority"]={**(s.get("authority") or {}),"required_reviewers":[to],"standby":[r for r in participants(s) if r in pool and r!=to]}
    seat_reset(mb,s)
    s["seat_since"]={**(s.get("seat_since") or {}),to:s["ownership_epoch"]}
    add_event(s,"seat-moved",by,handoff={"from":frm,"to":to,"epoch":s["ownership_epoch"]})
    return f"SEAT_MOVED from={frm} to={to} reason={why} epoch={s['ownership_epoch']}"

def seat_after_pause(mb,s,role,first):
    """After a pause is recorded for `role`, under the state lock: the holder's
    pause moves the seat to the first healthy standby. Returns the line to
    print and the notices to post once the lock is released."""
    if role not in seat_pool(s): return None,[]
    au=authority(s); owner=au["owner"]; sbs=au["standby"]; pz=pauses(s)[role]
    if role!=au["required_reviewers"][0]: return None,[]
    to=next((x for x in sbs if healthy(mb,s,x)),None)
    if to:
        line=seat_move(mb,s,to,"quota" if pz.get("reason")=="quota" else "rate_limited",role)
        return line,[(role,f"{line} resume_at={pz.get('resume_at') or '-'}\n{to} holds the reviewer seat. Review standing was reset: send it a new REVIEW_REQUEST.",f"{owner},{to}")]
    if not first: return None,[]
    line=f"SEAT_HOLDER_OUT role={role} standby={','.join(sbs)} resume_at={pz.get('resume_at') or '-'}"
    why="The standby cannot take the seat either" if len(sbs)==1 else "No standby can take the seat either"
    return line,[(role,f"{line}\n{why}; the session waits for whichever account is back first.",owner)]

def seat_after_recovery(mb,s,role):
    """After the holder's own pause clears, under the state lock, in the same
    rewrite: no agreement from before the outage may close the unit. Returns
    what `seat_after_pause` returns."""
    if role not in seat_pool(s) or role!=authority(s)["required_reviewers"][0]: return None,[]
    seat_reset(mb,s); add_event(s,"seat-returned",role,handoff={"to":role,"epoch":s["ownership_epoch"]})
    line=f"SEAT_HOLDER_BACK role={role} epoch={s['ownership_epoch']}"
    return line,[(role,f"{line}\nReview standing was reset: send a new REVIEW_REQUEST.",authority(s)["owner"])]

def seat_claim(mb,s,role):
    """A healthy standby takes the seat from a paused holder, under the state
    lock. Run on the standby's join and on its quota reading below the limit,
    so a standby that was never paused, or joined late, is not left out."""
    if role not in seat_pool(s): return None,[]
    au=authority(s); holder=au["required_reviewers"][0]
    if role==holder or holder not in pauses(s) or not healthy(mb,s,role): return None,[]
    if any(healthy(mb,s,x) for x in au["standby"][:au["standby"].index(role)]): return None,[]
    line=seat_move(mb,s,role,"available",role)
    return line,[(role,f"{line}\n{role} holds the reviewer seat. Review standing was reset: send it a new REVIEW_REQUEST.",au["owner"])]

def stage_notices(s,notes):
    """Record a seat transition's notices in `s`, for the save that records
    the transition: a command that dies before posting them leaves them owed."""
    if notes: s["seat_notices"]={"epoch":s["ownership_epoch"],"notes":[list(n) for n in notes]}

def post_notices(mb,s,notes):
    """Post a seat transition's notices after its state lock, each pinned to the
    epoch that transition left in `s`, then drop them from the record."""
    ep=s["ownership_epoch"]
    for by,text,to in notes:
        if mb.post(by,"NOTE",text,to=to,internal=True,expect_sid=s["session_id"],seat_epoch=ep) is None:
            print(f"SEAT_NOTICE_SUPERSEDED epoch={ep}: a later seat change posts its own notice",file=sys.stderr)
    if not notes: return
    with contextlib.suppress(Gone), Lock(mb.lock,make=False):
        fresh=mb.active()
        if fresh and fresh["session_id"]==s["session_id"] and (fresh.get("seat_notices") or {}).get("epoch")==ep:
            fresh.pop("seat_notices"); fresh["updated_at"]=now(); mb.save(fresh)

def owed_notices(mb):
    """Post the seat notices an interrupted command left recorded (T-6). Run by
    the commands that record them and by every waiting participant, so the
    owner and the new holder are told without the dead command's role acting."""
    s=mb.active(); owed=(s or {}).get("seat_notices")
    if not owed or s["status"] not in ("active","paused"): return
    post_notices(mb,{**s,"ownership_epoch":owed["epoch"]},[tuple(n) for n in owed["notes"]])

def apply_quota(mb,role,used,allowed,resume=None,expect_session=None,expect_epoch=None):
    """A provider's quota reading for `role`, applied under the state lock
    (T-6). A reading at QUOTA_LIMIT or above, or the provider's denial,
    records the role's pause. Only the provider's explicit allowance below the
    limit clears that pause or claims the seat. Anything else changes nothing.
    `used` may be None only with a denial. Returns `(s, line, seat, notes)`:
    the session as this reading left it, its QUOTA line, any seat line, and the
    seat notices to post once the lock is released."""
    if used is None and allowed!="no": raise SystemExit("--used-percent is needed unless --usage-allowed no")
    if used is not None and not 0<=used<=100: raise SystemExit("--used-percent must be between 0 and 100")
    owed_notices(mb)
    over=used is not None and used>=QUOTA_LIMIT
    out=over or allowed=="no"; ok=allowed=="yes" and used is not None and not over
    with Lock(mb.lock):
        s=require(mb,role,allow_paused=True)
        if expect_session and s["session_id"]!=expect_session:
            raise SystemExit(f"QUOTA_DESTINATION_CHANGED expected={expect_session} active={s['session_id']}")
        if role not in seat_pool(s): raise SystemExit("quota-observe needs a standby-seat session and a role that can hold its seat")
        if expect_epoch is not None and s["ownership_epoch"]!=expect_epoch:
            raise SystemExit(f"QUOTA_SEAT_CHANGED expected_epoch={expect_epoch} epoch={s['ownership_epoch']}")
        paused=role in pauses(s); seat,notes,action=None,[],"none"
        why="quota" if over else "usage-denied"
        if out and not paused:
            set_pause(s,role,{"role":role,"reason":why,"resume_at":resume,"at":now()})
            seat,notes=seat_after_pause(mb,s,role,True); action="paused"
        elif ok and paused:
            clear_pause(s,role); seat,notes=seat_after_recovery(mb,s,role); action="resumed"
        elif out:
            # The same reading again, after a command that died between the
            # session write and the health write.
            pz=pauses(s)[role]
            if (readj(mb.health(s,role),{}) or {}).get("status")!="rate_limited":
                mb.set_health(role,"rate_limited",pz.get("reason"),pz.get("resume_at"),s=s)
        elif ok and (readj(mb.health(s,role),{}) or {}).get("status")=="rate_limited":
            # Likewise for a recovery that died there: no pause is left, and
            # the stale record would keep this account from ever being healthy.
            mb.set_health(role,"ready",s=s)
        if action!="none":
            stage_notices(s,notes); settle_status(s); s["updated_at"]=now(); mb.save(s)
            if action=="paused": mb.set_health(role,"rate_limited",why,resume,s=s)
            else: mb.set_health(role,"ready",s=s)
        if ok and not seat:
            seat,notes=seat_claim(mb,s,role)
            if seat: stage_notices(s,notes); settle_status(s); s["updated_at"]=now(); mb.save(s)
    shown="-" if used is None else f"{used:g}"
    line=f"QUOTA role={role} used={shown} allowed={allowed} action={action}"+(f" resume_at={resume}" if action=="paused" and resume else "")
    return s,line,seat,notes

def quota_observe(a):
    """The `quota-observe` command: apply_quota(), print its lines, post its
    notices. The Codex notifier calls apply_quota() itself with fresh account
    data."""
    mb=MB(root(a.repo)); resume=fmt_ts(parse_ts(a.resume_at)) if a.resume_at else None
    s,line,seat,notes=apply_quota(mb,a.role,a.used_percent,a.usage_allowed,resume,a.expect_session,a.expect_epoch)
    print(line)
    if seat: print(seat)
    post_notices(mb,s,notes); return 0

def blocking_pauses(s): return {r:p.get("at") for r,p in pauses(s).items() if pause_blocks(s,r)}

def override_applies(s):
    """Whether the user's override stands: recorded for exactly these pauses."""
    o=s.get("pause_override")
    return bool(o) and s.get("status")=="paused" and o.get("pauses")==blocking_pauses(s)

def override_pause(a):
    """The user's explicit word that the owner may keep working while every seat
    account is paused (T-7). The session stays paused, so complete and
    next-unit stay refused until a reviewer is back and agrees."""
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True)
        if s["owner"]!=a.role: raise SystemExit("only the owner may record an override")
        block=blocking_pauses(s)
        if (not standby_on(s) or s.get("status")!="paused" or not block or any(r not in seat_pool(s) for r in block)
                or any(r not in pauses(s) for r in seat_pool(s))):
            raise SystemExit("override-pause needs a standby-seat session in which every seat account is paused")
        s["pause_override"]={"role":a.role,"actor":a.actor,"reason":a.reason,"at":now(),"pauses":block}
        add_event(s,"pause-override",a.role,a.actor); s["updated_at"]=now(); mb.save(s)
    print(f"PAUSE_OVERRIDE owner={a.role} pauses={','.join(sorted(block))}: the owner may write; complete and next-unit stay refused until a reviewer is back and agrees")
    return 0

# --- changing the standbys ------------------------------------------------------
#
# The user's word, through the owner, adds a seat account to the pool or removes
# a standby from it mid-session (T-8). The holder keeps the seat and nobody's
# review standing changes. Once either runs, the session requires
# `standby-change` for good: an older build assumes the participants fixed at
# `start` and would leave a removed standby's journal out of the transcript.

CHANGE="standby-change"
CHANGE_PROTOCOL="1.8"

def standby_change_session(mb,a):
    """The active session, under the state lock, if `a.role` may change its
    standbys: the owner of a strict session with no handoff pending and
    mailbox wake only."""
    s=require(mb,a.role,allow_paused=True)
    if s["owner"]!=a.role: raise SystemExit(f"only the owner may change the standbys; {s['owner']} owns the unit")
    if signoff_policy(s)!="strict": raise SystemExit("standbys need a strict session; this one uses --signoff legacy")
    if s.get("handoff"): raise SystemExit("a handoff is pending; settle ownership before changing the standbys")
    if native(s): raise SystemExit("standbys are refused in a native-wake session: a seat account is woken only by its own notifier, which reads its quota first")
    _migrate_pauses(s)
    return s

def seat_requires(s):
    """Set `requires` and `protocol` after a standby change: the seat features
    the new declaration needs, and `standby-change`. A host or instance
    feature stays once set, since a removed member's journal stays too."""
    auth=s["authority"]; req=set(s.get("requires") or [])-{STANDBY,POOL}|{CHANGE}
    if auth.get("standby"): req|={STANDBY}|({POOL} if pool_beyond_1_6(auth) else set())
    if any(r not in PARTICIPANTS for r in participants(s)): req.add("participant-instances")
    if any(host_of(r)=="agy" for r in participants(s)): req.add(HOST_AGY)
    s["requires"]=sorted(req); s["protocol"]=session_protocol(s)

def add_standby(a):
    """T-8: `a.standby` joins the session as the last standby. A plain pair
    becomes a standby-seat session whose reviewer holds the seat."""
    mb=MB(root(a.repo)); new=a.standby
    with Lock(mb.lock):
        s=standby_change_session(mb,a); parts=participants(s)
        if new in parts: raise SystemExit(f"{new} is already a participant")
        if not standby_on(s) and len(parts)!=2:
            raise SystemExit("add-standby turns only a two-participant session into a standby-seat session: the seat has one reviewer")
        if len(parts)>=4: raise SystemExit("a standby-seat session has at most four participants: the owner, the seat holder and two standbys")
        auth=declare_authority(parts+[new],s["owner"],None,",".join(authority(s)["standby"]+[new]))
        # Before the record names it: a crash between leaves a health file no
        # participant reads, never a returning member that looks joined.
        mb.set_health(new,"not_joined",s=s)
        if not mb.cursor(s,new).exists(): atomic(mb.cursor(s,new),v2_cursor({**s,"participants":parts+[new]},new,{}))
        if not standby_on(s): s["takeover_authorizations"]=[]
        s["participants"]=parts+[new]; s["authority"]=auth; s.pop("pause_override",None)
        former=[r for r in s.get("former_participants") or [] if r!=new]
        if former: s["former_participants"]=former
        else: s.pop("former_participants",None)
        seat_requires(s); holder=auth["required_reviewers"][0]
        add_event(s,"standby-added",a.role,a.actor,{"standby":new,"seat":holder})
        settle_status(s); s["updated_at"]=now(); mb.save(s)
    print(f"STANDBY_ADDED role={new} seat={holder} standby={','.join(auth['standby'])}: {new} invokes the skill without a task in its own terminal")
    return 0

def passed_over_unread(mb,s,role):
    """Whether mail the seat gate passes over still lies ahead of `role`'s cursor."""
    if role not in seat_pool(s): return False
    frm=v2_cursor(s,role,readj(mb.cursor(s,role),{}) or {})["from"]
    return any(visible(m,role) and seat_gate(s,m,role)=="skip" for snd in participants(s) if snd!=role
               for m in journal_after(mb,s,snd,int(frm[snd].get("peer_seq",0))))

def remove_standby(a):
    """T-8: the standby `a.standby` leaves the session; its journal stays. The
    last standby's removal leaves a plain pair."""
    mb=MB(root(a.repo)); gone=a.standby
    with Lock(mb.lock):
        s=standby_change_session(mb,a); au=authority(s)
        if not standby_on(s): raise SystemExit("remove-standby needs a standby-seat session")
        if gone in au["required_reviewers"]: raise SystemExit(f"{gone} holds the reviewer seat; only a standby can be removed")
        if gone not in au["standby"]: raise SystemExit(f"{gone} is not a standby (standby: {','.join(au['standby'])})")
        sb=[r for r in au["standby"] if r!=gone]
        # Mail from the removed standby would never be delivered, and once the
        # session is a plain pair the seat gate no longer passes over mail
        # addressed before the holder's stint.
        late=[r for r in participants(s) if r!=gone and (any(snd==gone for snd,_,_ in unread_for(mb,s,r))
                                                         or (not sb and passed_over_unread(mb,s,r)))]
        if late: raise SystemExit(f"REMOVE_UNREAD {','.join(late)}: read the waiting mail (watch or peek, and ack it under ack delivery), then remove {gone}")
        s["participants"]=[r for r in participants(s) if r!=gone]
        s["former_participants"]=[r for r in s.get("former_participants") or [] if r!=gone]+[gone]
        s["authority"]={"required_reviewers":au["required_reviewers"],"advisers":[],**({"standby":sb} if sb else {})}
        since={k:v for k,v in (s.get("seat_since") or {}).items() if k!=gone}
        if sb and since: s["seat_since"]=since
        else: s.pop("seat_since",None)
        s["caps"]={k:v for k,v in (s.get("caps") or {}).items() if k!=gone}
        s.pop("pause_override",None); clear_pause(s,gone)
        seat_requires(s)
        add_event(s,"standby-removed",a.role,a.actor,{"standby":gone,"seat":au["required_reviewers"][0]})
        settle_status(s); s["updated_at"]=now(); mb.save(s)
    print(f"STANDBY_REMOVED role={gone} seat={au['required_reviewers'][0]} standby={','.join(sb) or '-'}"+("" if sb else ": a plain pair again"))
    return 0

def verify_artifact(d,aid):
    """R-2: the manifest hashes to the id and every entry to its name and size;
    anything else is ARTIFACT_CORRUPT, never absent."""
    if any(reparse(p) for p in (d.parent,d,d/"files",d/"artifact.json")):
        raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    try: raw=(d/"artifact.json").read_bytes()
    except (FileNotFoundError,OSError): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    if hashlib.sha256(raw).hexdigest()!=aid: raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    try: m=json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError,json.JSONDecodeError): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    if (not isinstance(m,dict) or m.get("type") not in ARTIFACT_TYPES
        or not isinstance(m.get("files"),list) or not isinstance(m.get("generated"),list)):
        raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    for e in m["files"]+m["generated"]:
        if not isinstance(e,dict): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
        if e.get("deleted"): continue
        h=e.get("sha256","")
        if not ART_ID.fullmatch(str(h)): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
        f=d/"files"/h
        if reparse(f): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
        try: b=f.read_bytes()
        except (FileNotFoundError,OSError): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
        if hashlib.sha256(b).hexdigest()!=h or len(b)!=e.get("size"): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    return m

def store_artifact(mb,s,typ,role,meta,entries,generated=()):
    with Lock(mb.lock):
        fresh=require(mb,role)
        if any(fresh.get(k)!=s.get(k) for k in ("session_id","unit_id","ownership_epoch")):
            raise SystemExit("session changed during artifact capture; nothing stored")
        return _store_artifact(mb,s,typ,role,meta,entries,generated)

def _store_artifact(mb,s,typ,role,meta,entries,generated=()):
    """R-1/R-2: write the artifact once, into a temporary sibling that is then
    renamed into place. `entries` is (tree, path, bytes or None for a deletion);
    `generated` is (name, bytes). An id that already exists counts only after
    it verifies."""
    stored=[e for e in entries if e[2] is not None]
    if len(stored)+len(generated)>ART_MAX_FILES: raise SystemExit(f"ARTIFACT_TOO_LARGE: more than {ART_MAX_FILES} files")
    if sum(len(e[2]) for e in stored)+sum(len(g[1]) for g in generated)>ART_MAX_TOTAL:
        raise SystemExit(f"ARTIFACT_TOO_LARGE: more than {ART_MAX_TOTAL} bytes in all")
    blobs={}
    files=[]
    for tree,path,data in sorted(entries,key=lambda e:(e[0],e[1])):
        if data is None: files.append({"tree":tree,"path":path,"deleted":True}); continue
        h=hashlib.sha256(data).hexdigest(); blobs[h]=data
        files.append({"tree":tree,"path":path,"sha256":h,"size":len(data)})
    gen=[]
    for name,data in generated:
        h=hashlib.sha256(data).hexdigest(); blobs[h]=data
        gen.append({"name":name,"sha256":h,"size":len(data)})
    m={"type":typ,"created_by":role,"created_at":now(),"unit_id":s.get("unit_id"),
       "meta":meta,"files":files,"generated":gen}
    raw=canon(m); aid=hashlib.sha256(raw).hexdigest()
    base=art_dir(mb,s); final=base/aid
    if reparse(base) or reparse(final): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    if final.exists(): verify_artifact(final,aid); return aid,m
    base.mkdir(parents=True,exist_ok=True)
    tmp=base/f".tmp-{secrets.token_hex(8)}"
    (tmp/"files").mkdir(parents=True)
    try:
        for h,data in blobs.items():
            with open(tmp/"files"/h,"wb") as f: f.write(data); f.flush(); os.fsync(f.fileno())
        with open(tmp/"artifact.json","wb") as f: f.write(raw); f.flush(); os.fsync(f.fileno())
        try: os.rename(tmp,final)
        except OSError:
            if not final.exists(): raise
            verify_artifact(final,aid)
    finally:
        if tmp.exists(): rmtree_no_links(tmp)
    return aid,m

def md_headings(text):
    return {line.rstrip("\r") for line in text.split("\n")}

def validate_artifact(typ,meta,entries):
    """R-4: the shape the type names, and nothing more."""
    texts=[]
    for tree,path,data in entries:
        if data is None: raise SystemExit(f"ARTIFACT_INVALID {typ}: a deletion is only for a review pack")
        if typ in ("plan","design","document"):
            try: texts.append(data.decode("utf-8"))
            except UnicodeDecodeError: raise SystemExit(f"ARTIFACT_INVALID {typ}: {path} is not UTF-8 text")
    if typ=="document":
        if not entries: raise SystemExit("ARTIFACT_INVALID document: no file")
    elif typ in ("plan","design"):
        if len(entries)!=1: raise SystemExit(f"ARTIFACT_INVALID {typ}: exactly one Markdown file")
        lines=md_headings(texts[0])
        need=["## Goal","## Steps"] if typ=="plan" else ["## Problem","## Decision"]
        if typ=="plan" and not any(l.startswith("# ") for l in lines): raise SystemExit("ARTIFACT_INVALID plan: no '# <title>' line")
        for h in need:
            if h not in lines: raise SystemExit(f"ARTIFACT_INVALID {typ}: no '{h}' heading")
    elif typ=="dataset":
        if not isinstance(meta,dict) or meta.get("format") not in ("csv","jsonl","json") or not good_seq_or_zero(meta.get("rows")):
            raise SystemExit("ARTIFACT_INVALID dataset: meta needs format csv|jsonl|json and a whole-number rows")
        if len(entries)!=1: raise SystemExit("ARTIFACT_INVALID dataset: exactly one file")
        data=entries[0][2]
        try: text=data.decode("utf-8")
        except UnicodeDecodeError: raise SystemExit("ARTIFACT_INVALID dataset: not UTF-8")
        fmt=meta["format"]
        if fmt=="csv": n=max(0,sum(1 for _ in csv.reader(io.StringIO(text,newline="")))-1)
        elif fmt=="jsonl":
            rows=[l for l in text.split("\n") if l.strip()]
            for l in rows:
                try: json.loads(l)
                except json.JSONDecodeError: raise SystemExit("ARTIFACT_INVALID dataset: a jsonl line is not JSON")
            n=len(rows)
        else:
            try: v=json.loads(text)
            except json.JSONDecodeError: raise SystemExit("ARTIFACT_INVALID dataset: not JSON")
            if not isinstance(v,list): raise SystemExit("ARTIFACT_INVALID dataset: json must be a top-level array")
            n=len(v)
        if n!=meta["rows"]: raise SystemExit(f"ARTIFACT_INVALID dataset: {n} rows, meta says {meta['rows']}")
    elif typ in ("review-pack","summary"): raise SystemExit(f"ARTIFACT_INVALID {typ}: generated by its capture command, never by hand")
    else: raise SystemExit(f"ARTIFACT_INVALID: unknown type {typ!r} (types: {', '.join(sorted(ARTIFACT_TYPES))})")

def good_seq_or_zero(v): return isinstance(v,int) and not isinstance(v,bool) and v>=0

def artifact_put(a):
    repo=root(a.repo); mb=MB(repo); s=require(mb,a.role)
    meta=None
    if a.meta:
        try: meta=json.loads(a.meta)
        except json.JSONDecodeError: raise SystemExit("--meta must be JSON")
    if len(a.paths)>ART_MAX_FILES: raise SystemExit(f"ARTIFACT_TOO_LARGE: more than {ART_MAX_FILES} files")
    entries=[]; seen=set()
    for raw in a.paths:
        q=Path(raw)
        if q.is_absolute():
            try: rel=q.relative_to(repo).as_posix()
            except ValueError: raise SystemExit(f"INTAKE_REFUSED {raw}: outside the tree")
        else: rel=q.as_posix()
        if rel in seen: raise SystemExit(f"INTAKE_REFUSED {rel}: named twice")
        seen.add(rel); entries.append(("anchor",rel,pinned_read(repo,rel,ART_MAX_FILE)))
    validate_artifact(a.type,meta,entries)
    aid,m=store_artifact(mb,s,a.type,a.role,meta,entries)
    print(f"ARTIFACT {aid} type={a.type} files={len(m['files'])}"); return 0

def artifact_session(mb,a): return named_or_active(mb,getattr(a,"session",None))

def artifact_list(a):
    mb=MB(root(a.repo)); s=artifact_session(mb,a); d=art_dir(mb,s)
    if not d.is_dir() or reparse(d): return 0
    found=[(e,verify_artifact(e,e.name)) for e in d.iterdir() if ART_ID.fullmatch(e.name) and not reparse(e)]
    # Creation order (R-7): the time, then the type, then the id.
    for e,m in sorted(found,key=lambda x:(str(x[1].get("created_at","")),str(x[1].get("type","")),x[0].name)):
        print(f"ARTIFACT {e.name} type={m.get('type')} by={m.get('created_by')} unit={m.get('unit_id')} "
              f"files={len(m.get('files') or [])} generated={len(m.get('generated') or [])}")
    return 0

def artifact_open(mb,s,aid):
    if not ART_ID.fullmatch(aid or ""): raise SystemExit(f"unknown artifact {aid!r}")
    d=art_dir(mb,s)/aid
    if reparse(art_dir(mb,s)) or reparse(d): raise SystemExit(f"ARTIFACT_CORRUPT {aid}")
    if not d.is_dir(): raise SystemExit(f"unknown artifact {aid}")
    return d,verify_artifact(d,aid)

def artifact_show(a):
    mb=MB(root(a.repo)); s=artifact_session(mb,a); d,m=artifact_open(mb,s,a.id)
    print(f"ARTIFACT {a.id} type={m.get('type')} by={m.get('created_by')} unit={m.get('unit_id')} VERIFIED")
    print(json.dumps(m,ensure_ascii=False,indent=1,sort_keys=True)); return 0

def artifact_get(a):
    repo=root(a.repo); mb=MB(repo); s=artifact_session(mb,a); d,m=artifact_open(mb,s,a.id)
    out=Path(a.out).absolute()
    if os.path.lexists(out): raise SystemExit(f"--out {out} already exists")
    try:
        out.relative_to(mb.base.absolute()); raise SystemExit("--out must be outside the mailbox")
    except ValueError: pass
    plan=[]; seen=set()
    for e in m.get("files") or []:
        if e.get("deleted"): continue
        rel=f"{e.get('tree')}/{e.get('path')}"
        if intake_path_problem(str(e.get("path"))) or intake_path_problem(str(e.get("tree"))): raise SystemExit(f"refusing to write {rel}: it would leave {out}")
        plan.append((out/"trees"/str(e["tree"])/Path(*str(e["path"]).split("/")),e["sha256"]))
    for g in m.get("generated") or []:
        if intake_path_problem(str(g.get("name"))) or "/" in str(g.get("name")): raise SystemExit(f"refusing to write generated/{g.get('name')}")
        plan.append((out/"generated"/str(g["name"]),g["sha256"]))
    for dest,_ in plan:
        k=os.path.normcase(str(dest))
        if k in seen: raise SystemExit(f"refusing to write {dest}: two entries land there")
        seen.add(k)
    for dest,h in plan:
        dest.parent.mkdir(parents=True,exist_ok=True); dest.write_bytes((d/"files"/h).read_bytes())
    for e in m.get("files") or []:
        if e.get("deleted"): print(f"DELETED {e.get('tree')}/{e.get('path')}")
    print(f"GOT {a.id} files={len(plan)} into {out}"); return 0

def artifact_refs(mb,s,ids):
    """R-5: the `artifacts` key for a post, each id verified in this session."""
    if len(ids)>ART_MAX_REFS: raise SystemExit(f"at most {ART_MAX_REFS} artifacts on one message")
    refs=[]
    for aid in ids:
        _,m=artifact_open(mb,s,aid)
        refs.append({"id":aid,"type":m.get("type")})
    return refs

def changed_paths(repo,base,mode=None,manifest=None,strict=False):
    """Everything committed since `base`, plus everything currently uncommitted.

    One definition, used for the session's own tree and for every companion, so
    a reviewer cannot be shown two different notions of "changed".

    No-VCS mode answers the same question from the manifest written when the unit
    opened: every path whose content row differs, plus every path added or
    removed. Nothing goes in the "committed" half, because there are no commits —
    which is exactly the limitation the review request has to state out loud. A
    missing manifest returns the whole tree rather than nothing: over-reporting
    wastes a reviewer's attention, under-reporting hides a change.

    -z throughout: NUL-separated, never quoted, so a path containing a space, a
    tab, or a non-ASCII byte survives whatever core.quotePath is set to. The
    textual forms mangle all three, and a fixed-prefix slice additionally turned
    a rename's "old -> new" into one nonexistent path.

    `strict` is for a caller that must never read a failed Git call as "nothing
    changed": each call then checks its exit code and refuses, naming the
    subcommand. A strict read also lists both sides of a committed rename, its
    deleted source and its added destination, where Git's rename detection would
    list the destination alone. The default keeps these best-effort reads
    exactly as they were."""
    def run(*args):
        if not strict: return git(repo,*args,check=False)
        try: return git(repo,*args)
        except SystemExit as e: raise SystemExit(f"git {args[0]} failed: {(str(e.code).strip().splitlines() or ['no message'])[0]}") from None
    if (mode or mailbox_vcs(repo))=="none":
        live={r:(k,str(s),d) for r,k,s,d in scan_tree(repo)}
        was=read_manifest(manifest) if manifest else None
        if was is None: return [],sorted(live)
        return [],sorted({p for p in set(live)|set(was) if live.get(p)!=was.get(p)})
    if base=="UNBORN":
        # The unit began before the first commit, so "committed since the base"
        # is the whole tree. `git diff HEAD` would compare HEAD to the worktree
        # instead and hand back nothing once the work was committed and the tree
        # was clean - an empty review set for a finished change.
        tracked=[x for x in run("ls-tree","-r","--name-only","-z","HEAD").split(chr(0)) if x]
    else:
        renames=("--no-renames",) if strict else ()
        tracked=[x for x in run("diff","--name-only","-z",*renames,f"{base}..HEAD").split(chr(0)) if x]
    parts=[x for x in run("status","-z","--porcelain=v1","--untracked-files=all").split(chr(0)) if x]
    dirty=[]; i=0
    while i<len(parts):
        ent=parts[i]; code,path=ent[:2],ent[3:]
        dirty.append(path)
        # R/C can appear in either column: a staged rename puts it in the index
        # slot, an unstaged one in the worktree slot. Checking only the first
        # dropped the source path of a worktree rename.
        if len(code)>1 and ("R" in code or "C" in code) and i+1<len(parts):
            dirty.append(parts[i+1]); i+=1
        i+=1
    return tracked,dirty

def digest_rows(root_dir,paths):
    rows=[]
    for f in paths:
        fp=Path(root_dir)/f
        try: rows.append((hashlib.sha256(fp.read_bytes()).hexdigest()[:12],f))
        except (FileNotFoundError,IsADirectoryError,PermissionError): rows.append(("gone/unreadable",f))
    return rows

SECRET_SHAPES=[re.compile(p) for p in (
    r"(?is)-----BEGIN[A-Z ]*PRIVATE KEY-----.*?(?:-----END[A-Z ]*PRIVATE KEY-----|$)",
    r"(?i)\bBearer\s+[A-Za-z0-9._~+/-]+=*",
    r"[a-zA-Z][a-zA-Z0-9+.\-]*://[^\s:/@]+:[^\s:/@]+@[^\s]+",
    r"(?i)(password|passwd|secret|token|api[_-]?key)\s*[=:]\s*\S+",
    r"sk-[A-Za-z0-9_-]{16,}", r"gh[pousr]_[A-Za-z0-9]{20,}", r"AKIA[0-9A-Z]{16}",
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----")]

def redact_text(s):
    for r in SECRET_SHAPES: s=r.sub("[REDACTED]",s)
    return s

def companion_scope(mb,s,ci,c,strict=False):
    """A companion's changed paths inside its write scope, and outside it: one
    definition for the request and for its pack. `strict` as in changed_paths:
    a failed Git call refuses instead of reading as "nothing changed"."""
    croot=Path(c["root"]); cbase=c.get("head") or "UNBORN"; cvcs=c.get("vcs") or "git"
    ct,cd=changed_paths(croot,cbase,cvcs,mb.manifest(s,ckey(c,ci)),strict=strict)
    allp=sorted({x for x in ct+cd if x}); inside=[f for f in allp if glob_match(c["write"],f)]
    return croot,cbase,cvcs,inside,[f for f in allp if f not in set(inside)]

def tree_section(name,troot,vcs,base,paths,manifest):
    """One tree's part of review.diff: a textual diff for Git, an honest change
    list for a tree with no history (R-4)."""
    head=f"### tree {name} ({'git' if vcs!='none' else 'no VCS'}, base {base})"
    if not paths: return head+"\n(no changed paths)\n"
    if vcs=="none":
        was=read_manifest(manifest) or {}
        live={r:d for r,k,sz,d in scan_tree(troot)}
        lines=[head,"A change list, not a diff: the unit's manifest keeps digests, not the old bytes."]
        for p in paths:
            old=was.get(p,(None,None,None))[2] if p in was else None
            lines.append(f"{p} was={old or 'absent'} now={live.get(p) or 'deleted'}")
        return "\n".join(lines)+"\n"
    frm=base if base!="UNBORN" else "4b825dc642cb6eb9a060e54bf8d69288fbee4904"
    tracked=set(x for x in git(troot,"ls-files","-z",check=False).split(chr(0)) if x)
    at_base=set(x for x in git(troot,"ls-tree","-r","--name-only","-z",base,check=False).split(chr(0)) if x) if base!="UNBORN" else set()
    known=[p for p in paths if p in tracked or p in at_base]
    out=[head]
    if known: out.append(git(troot,"diff","--no-color","--no-ext-diff",frm,"--",*known,check=False).rstrip("\n"))
    for p in paths:
        if p in known: continue
        fp=Path(troot)/p
        if not fp.is_file(): continue
        b=fp.read_bytes()
        try: text=b.decode("utf-8")
        except UnicodeDecodeError:
            out.append(f"new untracked file {p}: binary, {len(b)} bytes, sha256 {hashlib.sha256(b).hexdigest()}"); continue
        lines=text.split("\n"); ended=lines[-1]==""
        if ended: lines=lines[:-1]
        out.append(f"new untracked file {p}\n"+"\n".join("+"+l for l in lines)+("" if ended else "\n\\ No newline at end of file"))
    return "\n".join(out)+"\n"

def build_pack(a,repo,mb,s,vcs,base,files):
    """R-4: the review pack for exactly the set this request fingerprints, in
    every tree of the boundary, or PACK_TOO_LARGE and nothing stored."""
    entries=[]; trees=[]; sections=[]
    def take(tree,troot,paths):
        for f in paths:
            fp=Path(troot)/f
            if not os.path.lexists(fp): entries.append((tree,f,None)); continue
            try: entries.append((tree,f,pinned_read(troot,f,ART_MAX_FILE)))
            except SystemExit as e:
                if "larger than" in str(e): raise SystemExit(f"PACK_TOO_LARGE {tree}/{f}; use verify-request without --pack")
                raise
    def current(troot,tvcs):
        if tvcs=="none": return tree_digest(scan_tree(troot))
        return git(troot,"rev-parse","--verify","-q","HEAD",check=False).strip() or "UNBORN"
    take("anchor",repo,files)
    trees.append({"name":"anchor","vcs":"none" if vcs=="none" else "git","base":base,"current":current(repo,vcs),"changed":len(files)})
    sections.append(tree_section("anchor",repo,vcs,base,files,mb.manifest(s)))
    for ci,c in enumerate(s.get("companions") or []):
        croot,cbase,cvcs,inside,_=companion_scope(mb,s,ci,c)
        take(c["name"],croot,inside)
        trees.append({"name":c["name"],"vcs":"none" if cvcs=="none" else "git","base":cbase,"current":current(croot,cvcs),"changed":len(inside)})
        sections.append(tree_section(c["name"],croot,cvcs,cbase,inside,mb.manifest(s,ckey(c,ci))))
    meta={"trees":trees,"absent":[c["name"] for c in (s.get("absent_companions") or [])],"unit_id":s.get("unit_id")}
    if getattr(a,"test_result",None) is not None: meta["tests"]=a.test_result
    # The diff and bytes must describe the same snapshot, including companion
    # trees. A concurrent edit invalidates this pack instead of mixing states.
    roots={"anchor":repo,**{c["name"]:Path(c["root"]) for c in s.get("companions") or []}}
    for tree,path,data in entries:
        fp=roots[tree]/path
        if data is None:
            if os.path.lexists(fp): raise SystemExit(f"INTAKE_CHANGED {tree}/{path}; nothing stored")
        elif pinned_read(roots[tree],path,ART_MAX_FILE)!=data:
            raise SystemExit(f"INTAKE_CHANGED {tree}/{path}; nothing stored")
    stored=[e for e in entries if e[2] is not None]
    diff="\n".join(sections).encode("utf-8")
    if len(stored)+1>ART_MAX_FILES or sum(len(e[2]) for e in stored)+len(diff)>ART_MAX_TOTAL:
        raise SystemExit("PACK_TOO_LARGE: the changed set does not fit an artifact; use verify-request without --pack")
    return store_artifact(mb,s,"review-pack",a.role,meta,entries,[("review.diff",diff)])

# `verify-request --pack --tests` budget, and the grace for collecting output
# once the command's managed job or process group has been terminated.
TESTS_TIMEOUT_S,TESTS_DRAIN_S=1800,30

def end_managed(proc,job,contained):
    """End a `--tests` command: its job when it was `contained` in one
    (Windows), else its process group (POSIX) or, before containment, the
    process itself. Then wait up to TESTS_DRAIN_S for its output to close.
    Returns None when that is shown, else what could not be shown."""
    problem=None
    try:
        if os.name!="nt": os.killpg(proc.pid,signal.SIGKILL)
        elif contained:
            if not kernel32().TerminateJobObject(job,1): problem=str(win_failure("TerminateJobObject"))
        else: proc.kill()
    except ProcessLookupError: pass
    except OSError as e: problem=f"ending pid {proc.pid} failed: {e}"
    try: proc.communicate(timeout=TESTS_DRAIN_S)
    except subprocess.TimeoutExpired: problem=problem or f"its output was still open {TESTS_DRAIN_S} s later"
    except (OSError,ValueError) as e: problem=problem or f"its output could not be drained: {e}"
    return problem

def run_tests(cmd,cwd):
    """Run a `--tests` command and return `(rc, stdout+stderr)`.

    The command runs in a job of its own (Windows: created suspended, assigned,
    then resumed, so nothing it starts escapes the assignment) or in a new
    process group (POSIX). Past TESTS_TIMEOUT_S that job or group is terminated
    and the call refuses with TESTS_TIMEOUT, storing nothing. An interruption
    while it runs (Ctrl-C included, which no longer reaches a new process group)
    ends it the same way and is then re-raised. This cancels the managed job or
    group; it is not a sandbox: a POSIX descendant that leaves the group with
    setsid is out of reach. On success nothing is ended: the job has no
    kill-on-close, so a process the command left running keeps running."""
    kw=dict(shell=True,cwd=cwd,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,encoding="utf-8",errors="replace")
    job=handle=None
    if os.name=="nt":
        kind="job"
        try:
            job=new_job(kill_on_close=False)
            proc=subprocess.Popen(cmd,creationflags=CREATE_SUSPENDED,**kw)
        except (ContainmentError,OSError) as e:
            close_handles(job)
            raise SystemExit(f"TESTS_NOT_RUN: --tests could not be started in a job ({e}); nothing was stored")
        contained=False
        try:
            handle=kernel32().OpenProcess(JOB_PROCESS_ACCESS,False,proc.pid)
            if not handle: raise win_failure(f"OpenProcess({proc.pid})")
            assign(job,handle); contained=True
            resume_suspended(proc.pid)
        except BaseException as e:
            try: problem=end_managed(proc,job,contained)
            finally: close_handles(handle,job)
            if not isinstance(e,ContainmentError):
                if problem: print(f"TESTS_INTERRUPTED: ending the --tests {kind} (pid {proc.pid}) is unverified: {problem}",file=sys.stderr)
                raise
            ended=f"ending it is unverified: {problem}" if problem else "it was ended before it ran"
            raise SystemExit(f"TESTS_NOT_RUN: --tests could not be contained ({e}); {ended}. Nothing was stored")
    else:
        kind="process group"
        proc=subprocess.Popen(cmd,start_new_session=True,**kw)
    try:
        try:
            out,err=proc.communicate(timeout=TESTS_TIMEOUT_S)
            return proc.returncode,out+err
        except subprocess.TimeoutExpired:
            problem=end_managed(proc,job,True)
        except BaseException:
            problem=end_managed(proc,job,True)
            if problem: print(f"TESTS_INTERRUPTED: ending the --tests {kind} (pid {proc.pid}) is unverified: {problem}",file=sys.stderr)
            raise
        if problem:
            raise SystemExit(f"TESTS_TIMEOUT: --tests did not finish within {TESTS_TIMEOUT_S} s; ending its {kind} "
                             f"(pid {proc.pid}) is unverified: {problem}. Nothing was stored")
        raise SystemExit(f"TESTS_TIMEOUT: --tests did not finish within {TESTS_TIMEOUT_S} s; its {kind} was "
                         f"terminated and nothing was stored")
    finally:
        close_handles(handle,job)

def verify_request(a):
    """Emit a self-contained verification request for a fresh, uninvolved reader.

    By the end of a long session both roles share one story about the work, and
    a review by someone who already believes it is worth less than it looks.
    This produces a request a cold reader can act on: what to check, how, and
    against which exact bytes.

    What the isolation actually is: nothing here writes, the block carries no
    mailbox path and no transcript excerpt, and the harness stays two-role -
    no third journal, health file, or cursor, because the reply comes back
    through the human who ran it. What it is *not* is a sandbox. The block names
    the working-tree root, and a reader who knows this skill's conventions could
    walk to the mailbox from there. The guarantee is that nothing hands the
    narrative over, plus an explicit prohibition against going to look; it is not
    that looking is impossible.

    Its verdict is advisory. `complete` requires the *peer's* AGREE and reads the
    peer's journal to find it, so a verdict pasted back can inform the navigator
    but can never stand in for it. Anything else would weaken the one mechanical
    guarantee that a second agent signed off."""
    repo=root(a.repo); mb=MB(repo); s=require(mb,a.role)
    if getattr(a,"pack",False) and getattr(a,"tests",None):
        rc,output=run_tests(a.tests,repo)
        a.test_result={"command":redact_text(a.tests),"rc":rc,
                       "tail":redact_text("\n".join(output.splitlines()[-20:]))}
    vcs=s.get("vcs") or mailbox_vcs(repo)
    files=list(a.file or [])
    base=s.get("base_head") or "UNBORN"
    if not files:
        tracked,dirty=changed_paths(repo,base,vcs,mb.manifest(s))
        # The default set sweeps untracked files too, because a brand-new source
        # file is exactly what a reviewer must see. That also sweeps the scratch
        # this very command is being fed and piped into, which is noise at best
        # and a hash stale before it is read at worst. Drop what we can identify:
        # our own criteria file, and the mailbox. The rest is why `--file` exists.
        skip=set()
        if a.criteria_file:
            try: skip.add(Path(a.criteria_file).resolve().relative_to(repo).as_posix())
            except ValueError: pass
        # Component match, not prefix: `.pair-programming-notes.md` is an
        # ordinary file and startswith() was hiding it from review.
        def in_mailbox(f): return Path(f).parts[:1]==(PAIR_DIR,)
        files=sorted({f for f in tracked+dirty if f and not in_mailbox(f) and f not in skip})
    rows=digest_rows(repo,files)
    crit=Path(a.criteria_file).read_text(encoding="utf-8").strip() if a.criteria_file else (a.criteria or "").strip()
    if not crit: raise SystemExit("acceptance criteria required; a request a cold reader cannot act on is not worth the round")
    try: rnd=int(a.round)
    except (TypeError,ValueError): raise SystemExit(f"--round must be a whole number 1-3, not {a.round!r}")
    if not 1<=rnd<=3: raise SystemExit(f"--round must be 1-3 (the review cap); got {rnd}")
    out=["FRESH-EYES VERIFICATION REQUEST","",
         f"Working tree: {repo}",
         f"Work unit: {unit_label(s.get('work_unit'),s.get('unit_id'))}   Review round: {rnd}",
         *([f"Your findings inform the required reviewers ({', '.join(authority(s)['required_reviewers'])})"
            +(f" and the advisers ({', '.join(authority(s)['advisers'])})" if authority(s)['advisers'] else "")
            +"; they never replace a reviewer's own verdict."] if len(participants(s))>2 else []),
         (f"Base content digest for this unit: {base}" if vcs=="none" else f"Base commit for this unit: {base}"),""]
    out += (["This directory is not under version control. There is no diff to run and no",
             "history to walk: the change is defined as the difference between the file",
             "digests recorded when this unit opened and the bytes on disk now. Two",
             "consequences you should not have to infer —",
             "  - an edit that was made and then reverted is invisible here, and so is every",
             "    intermediate state; you are reviewing the end state only.",
             "  - a path listed below whose digest reads gone/unreadable was deleted.",
             "Read the named files directly."] if vcs=="none" else
            # --no-optional-locks on every command handed to the reader: a plain
            # `git status` refreshes and rewrites .git/index (why `git()` sets
            # GIT_OPTIONAL_LOCKS=0), which breaks the read-only rule below. The
            # global flag rather than the variable, so it works in any shell.
            ["Reproduce the change with either of these (both non-mutating):",
             (f"  git --no-optional-locks diff {base}..HEAD" if base!="UNBORN" else "  git --no-optional-locks log --patch   # the unit began before the first commit"),
             "  git --no-optional-locks status --porcelain=v1 --untracked-files=all   # uncommitted work, if any"])
    out += ["",
         "You were opened in a new session so that you carry none of the implementation",
         "narrative. That absence is the whole value — do not reconstruct it, and do not go",
         "looking for it. Read only the repositories and the change described below.","",
         "Rules, all hard:",
         "- Read-only end to end. Create, edit, or delete nothing — no commits, no branches,",
         "  no staging, not even an untracked or generated file. If a check below would write,",
         "  report it unrun and substitute a non-writing equivalent if one exists.",
         "- Do not look for, or read, any pairing mailbox, journal, transcript, or session",
         "  log, even if you find one. It would anchor you to the story this role exists to",
         "  be free of.",
         "- If what you find does not match what is described here, say so and stop rather",
         "  than improvising a scope.","",
         "Acceptance criteria:",crit,"",
         "Files under review (sha256 prefix — re-hash before judging; a mismatch means the",
         "tree moved under this request and you should say so rather than review stale bytes):"]
    out += [f"  {h}  {f}" for h,f in rows] or ["  (none — the request names no changed file, which is itself worth reporting)"]
    if not a.file:
        out += ["","(That set is: every path whose content differs from the manifest taken when",
                "this unit opened, plus every path added or removed since. Scratch files count,",
                "and so does anything a build wrote. If something there is not work, the request",
                "should have pinned the set explicitly; say so rather than reviewing it.)"] if vcs=="none" else \
               ["","(That set is: everything committed since this unit's base, plus everything",
                "currently uncommitted — including files that were already dirty when the unit",
                "began, and including untracked scratch. It is deliberately over-broad rather",
                "than a true delta. If something there is not work, the request should have",
                "pinned the set explicitly; say so rather than reviewing it.)"]
    # Companions are part of the change, so they are part of the request. A plan
    # record is exactly where a claim outlives the code that justified it, which
    # makes it the last place an omission is safe.
    # Read from the frozen record, never re-resolved: a binding edited mid-session
    # must not change what this request says the boundary was.
    for c in (s.get("absent_companions") or []):
        out += ["",f"Companion repository: {c['name']}, ABSENT on this machine ({c['reason']})",
                f"  Declared for: {c['why']}",
                f"  Declared write scope, not granted this session: {', '.join(c['write'])}"]
    for ci,c in enumerate(s.get("companions") or []):
        croot,cbase,cvcs,inside,outside=companion_scope(mb,s,ci,c)
        out += ["",f"Companion repository: {c['name']}",
                f"  Root: {c['root']}",
                f"  Declared for: {c['why']}",
                f"  This session may write only: {', '.join(c['write'])}",
                (f"  Base content digest for this unit: {cbase}" if cvcs=="none" else f"  Base commit for this unit: {cbase}"),
                ("  Not under version control: the set below is a digest delta against that base,"
                 " with no history behind it" if cvcs=="none" else
                 f'  Reproduce with: git -C "{c["root"]}" --no-optional-locks diff {cbase}..HEAD' if cbase!="UNBORN"
                 else f'  Reproduce with: git -C "{c["root"]}" --no-optional-locks log --patch'),
                "  Files under review there (same digest recipe):"]
        out += [f"    {h}  {f}" for h,f in digest_rows(croot,inside)] or ["    (none changed)"]
        if outside:
            out += ["","  Changed there but OUTSIDE that declared scope. This session was not"
                       " permitted",
                    "  to write these, so treat them as a finding rather than as work under"
                       " review:"]
            out += [f"    {f}" for f in outside]
    if getattr(a,"pack",False):
        aid,pm=build_pack(a,repo,mb,s,vcs,base,files)
        out += ["",f"Review pack: {aid}",
                "  An immutable copy of every file above as it is now, deletions marked, and",
                "  review.diff. Read it with: artifact show / artifact get --out <dir>."]
    checks=list(a.check or [])
    out += ["","Checks to run (non-mutating):"] + ([f"  {c}" for c in checks] or
            ["  (none named — inspect the diff and say what you could not verify without one)"])
    out += ["","Answer with a verdict whose first line is exactly one of:",
            "  AGREE round=<n> blocking=0 important=<n>",
            "  REVISE round=<n> blocking=<n> important=<n>",
            f"using round={rnd}. Then list only actionable findings, one per line, as",
            "  path:line — problem — fix",
            "Name the sha prefixes you formed the verdict against. Then stop.","",
            "This verdict is advisory. It goes back to the pair, who weigh it and issue their",
            "own review. Nothing you write here closes the work, so say what you actually",
            "found rather than what would let it pass."]
    print("\n".join(out))
    if getattr(a,"pack",False): print(f"ARTIFACT {aid} type=review-pack files={len(pm['files'])}")
    return 0

def journal_rows(mb,s,role):
    p=mb.journal(s,role); out=[]
    if not p.exists(): return out
    return journal_records(p)

def thread_of(m): return m.get("thread_id") or m.get("msg_id")

# A STOP is a correctness or safety objection and an ESCALATE is unresolved
# disagreement: neither may be scoped away by which thread it was posted in.
GLOBAL_DECISIONS={"STOP","ESCALATE"}

def reviewer_standing(mb,s,r):
    """Required reviewer r's standing decision on the current unit, or why none.

    Returns (message, None) or (None, reason). With more than one non-owner a
    reviewer's position is read from the review it was asked for, not from
    whatever it last said to anyone:

    - the candidates are r's messages in this unit above r's verdict floor that
      are either a VERDICT, CHALLENGE or open question to the owner in the
      thread of the owner's latest REVIEW_REQUEST naming r, or any STOP or
      ESCALATE by r, in any thread;
    - the latest candidate stands. Only a later AGREE by r in the review
      thread retires r's own STOP or ESCALATE; nobody can clear it for r."""
    o=s["owner"]; unit=s.get("unit_id"); floor=int((s.get("verdict_floor") or {}).get(r,0))
    reqs=[m for m in journal_rows(mb,s,o) if m.get("kind")=="REVIEW_REQUEST" and m.get("unit_id")==unit and r in (m.get("to") or [])]
    thread=thread_of(reqs[-1]) if reqs else None
    best=None
    for m in journal_rows(mb,s,r):
        if m.get("unit_id")!=unit or int(m.get("seq",0))<=floor or other_epoch(s,m): continue
        # Nothing r wrote as the owner is r's verdict on the work. Messages
        # without the stamp predate it and are judged by the floor alone.
        if m.get("owner")==r: continue
        k=m.get("kind")
        scoped=(thread is not None and thread_of(m)==thread and o in (m.get("to") or [])
                and (k in ("VERDICT","CHALLENGE") or m.get("expect_reply")))
        if scoped or k in GLOBAL_DECISIONS:
            if best is None or int(m.get("seq",0))>int(best.get("seq",0)): best=m
    if best is None:
        return None,(f"{r}: no review requested from it in this unit" if thread is None else f"{r}: no verdict since the unit boundary or resume")
    why=agreement_problem(s,best)
    if why and signoff_policy(s)=="strict" and best.get("kind")=="VERDICT":
        return None,f"{r}: {decision_text(best)} is not a strict AGREE: {why}"
    if why: return None,f"{r}: {best.get('kind')} #{best.get('seq')} stands"
    return best,None

# --- review snapshots ---------------------------------------------------------
#
# A session that requires "review-snapshot" closes a unit only on the bytes its
# reviewers saw. The owner's REVIEW_REQUEST records every changed path (against
# the unit's base commit plus the working tree, in the anchor and in each
# companion's write scope) with the SHA-256 of its working-tree bytes; complete
# and next-unit recompute it and refuse on any difference.

SNAPSHOT="review-snapshot"

SNAPSHOT_DEFAULT_HOSTS=("claude","codex","agy")
def snapshot_on(s): return SNAPSHOT in (s.get("requires") or [])
def snapshot_mark(m):
    """The digest a REVIEW_REQUEST pinned, for its mail heading: the reviewer
    names it in the verdict instead of hashing each file."""
    return f" snapshot={m['review_snapshot']}" if m.get("review_snapshot") else ""

def entry_value(root_dir,rel):
    """One path's snapshot value: a file's byte digest, a link's target digest,
    "gone" for a path that is verifiably absent, "unreadable" or "unsupported".

    Links are hashed as link data and never followed, and a path whose parent
    resolves outside the tree is unsupported: the review never reaches beyond
    the scope it was asked about."""
    root_dir=Path(root_dir); p=root_dir/rel
    try:
        parent=p.parent.resolve()
        if parent!=root_dir.resolve() and root_dir.resolve() not in parent.parents: return "unsupported"
    except OSError: return "unreadable"
    try: st=os.lstat(p)
    except FileNotFoundError: return "gone"
    except OSError: return "unreadable"
    if stat.S_ISLNK(st.st_mode):
        try: return "link:"+hashlib.sha256(os.fsencode(os.readlink(p))).hexdigest()
        except OSError: return "unreadable"
    if not stat.S_ISREG(st.st_mode): return "unsupported"
    try: return hashlib.sha256(p.read_bytes()).hexdigest()
    except OSError: return "unreadable"

def review_snapshot(mb,s):
    """{tree key: {path: value}} for the current unit: the anchor and every
    companion, each against the unit's own base."""
    repo=mb.repo; vcs=s.get("vcs") or mailbox_vcs(repo)
    tracked,dirty=changed_paths(repo,s.get("base_head") or "UNBORN",vcs,mb.manifest(s),strict=True)
    paths=sorted({x for x in tracked+dirty if x and x!=PAIR_DIR and not x.startswith(PAIR_DIR+"/")})
    trees={"anchor":{x:entry_value(repo,x) for x in paths}}
    for ci,c in enumerate(s.get("companions") or []):
        croot,_,_,inside,_=companion_scope(mb,s,ci,c,strict=True)
        trees[ckey(c,ci)]={x:entry_value(croot,x) for x in inside}
    return trees

def snapshot_digest(trees):
    return "S:"+hashlib.sha256(json.dumps(trees,sort_keys=True,separators=(",",":")).encode()).hexdigest()[:12]

def snapshot_label(s,key,path):
    if key=="anchor": return path
    i=int(key[1:]); comps=s.get("companions") or []
    return f"{comps[i]['name'] if i<len(comps) else key}:{path}"

def snapshot_problems(s,trees):
    """Paths whose value can never be reviewed as bytes."""
    return [snapshot_label(s,k,p) for k,t in sorted(trees.items()) for p,v in sorted(t.items()) if v in ("unreadable","unsupported")]

def snapshot_changes(s,old,new):
    out=[]
    for k in sorted(set(old)|set(new)):
        a,b=old.get(k) or {},new.get(k) or {}
        out+=[snapshot_label(s,k,p) for p in sorted(set(a)|set(b)) if a.get(p)!=b.get(p)]
    return out

def publish_review(fresh,role,seq,mid,trees):
    """Make a REVIEW_REQUEST the unit's current review, under the state lock.

    Called only after the request's append has landed, so a failed append never
    leaves a review standing. A request older than the current one, or than a
    withdrawal, never reinstates itself: each role's floor only moves up."""
    floor=int((fresh.get("review_floor") or {}).get(role,0))
    cur=fresh.get("review") or {}
    if seq<=floor or (cur.get("role")==role and int(cur.get("seq",0))>=seq): return
    fresh["review"]={"request":mid,"role":role,"seq":seq,"unit_id":fresh.get("unit_id"),"digest":snapshot_digest(trees),"trees":trees}
    fresh["review_floor"]={**(fresh.get("review_floor") or {}),role:seq}

def snapshot_close_check(mb,s,agrees):
    """Refuse a close whose AGREE does not answer the current request, or whose
    reviewed bytes changed since."""
    rv=s.get("review")
    if not rv or rv.get("unit_id")!=s.get("unit_id"):
        raise SystemExit("REVIEW_SNAPSHOT_MISSING: there is no current review request in this unit; post a REVIEW_REQUEST and get a verdict on it")
    # A newer request or withdrawal can be durable in the journal while its
    # writer still waits for the state lock to publish it (or never managed
    # to). The journal, not the published state, is what the owner said last.
    newer=[m.get("msg_id") or f"{m.get('role')}:{m.get('seq')}" for m in journal_rows(mb,s,rv["role"])
           if m.get("unit_id")==s.get("unit_id") and int(m.get("seq",0))>int(rv.get("seq",0))
           and (m.get("kind")=="REVIEW_REQUEST" or (m.get("kind")=="NOTE" and (m.get("body") or "").startswith("REVIEW_WITHDRAWN ")))]
    if newer:
        raise SystemExit(f"REVIEW_SNAPSHOT_UNSETTLED request={rv['request']} newer={','.join(newer)}: a later review request or withdrawal "
                         "is not the published review; wait for it to settle, or post a new REVIEW_REQUEST")
    stale=[m.get("msg_id") or f"{m.get('role')}:{m.get('seq')}" for m in agrees if m.get("reply_to")!=rv["request"]]
    if stale:
        raise SystemExit(f"REVIEW_SNAPSHOT_STALE request={rv['request']}: the AGREE ({', '.join(stale)}) does not answer the current review request; "
                         "an AGREE must be posted with --reply-to the current request")
    now_trees=review_snapshot(mb,s)
    bad=snapshot_problems(s,now_trees)
    if bad: raise SystemExit(f"REVIEW_SNAPSHOT_UNSUPPORTED paths={','.join(bad)}: these cannot be reviewed as bytes")
    changed=snapshot_changes(s,rv["trees"],now_trees)
    if changed:
        raise SystemExit(f"REVIEW_SNAPSHOT_CHANGED request={rv['request']} paths={','.join(changed)}: the reviewed set changed after the request; "
                         "post a new REVIEW_REQUEST (it supersedes the old one) and get a fresh verdict")

def review_withdraw(a):
    mb=MB(root(a.repo)); s=require(mb,a.role)
    if not snapshot_on(s): raise SystemExit("this session does not use review snapshots; there is nothing to withdraw")
    if s["owner"]!=a.role: raise SystemExit("only the current owner may withdraw its review request")
    rv=s.get("review")
    if not rv: raise SystemExit("no review request is current in this unit")
    why=(getattr(a,"reason",None) or "").strip()
    m=mb.post(a.role,"NOTE",f"REVIEW_WITHDRAWN request={rv['request']}"+(f"\n{why}" if why else ""),internal=True,expect_unit=s.get("unit_id"))
    with Lock(mb.lock):
        fresh=require(mb,a.role)
        cur=fresh.get("review") or {}
        if cur.get("request")==rv["request"]: fresh["review"]=None
        fresh["review_floor"]={**(fresh.get("review_floor") or {}),a.role:max(int(m["seq"]),int((fresh.get("review_floor") or {}).get(a.role,0)))}
        fresh["updated_at"]=now(); mb.save(fresh)
    print(f"REVIEW_WITHDRAWN request={rv['request']}"); return 0

def unresolved_steers(mb,s,owner):
    """Peer STEERs in this unit that no later post by the owner names."""
    unit=s.get("unit_id"); mine=[m for m in journal_rows(mb,s,owner) if m.get("unit_id")==unit]
    out=[]
    for r in participants(s):
        if r==owner: continue
        for m in journal_rows(mb,s,r):
            if m.get("unit_id")!=unit or m.get("kind")!="STEER": continue
            mid=m.get("msg_id") or f"{r}:{m.get('seq')}"
            named=any(x.get("at","")>=m.get("at","") and (x.get("reply_to")==mid or mid in (x.get("body") or "")
                      or re.search(rf"(?<![\w:])#{m.get('seq')}\b",x.get("body") or "")) for x in mine)
            if not named: out.append(mid)
    return out

def peer_agreed(mb,s,role):
    """The peer's standing AGREE, or a SystemExit explaining why there isn't one.

    Shared by `complete` and `next-unit` because both close a unit of work and
    neither may do it on the owner's say-so alone. A second copy of this check
    would be a second definition of what counts as sign-off."""
    strict=signoff_policy(s)=="strict"
    if len([x for x in participants(s) if x!=role])>1:
        # Every required reviewer; a majority never closes. Advisers are never read.
        stand=[reviewer_standing(mb,s,r) for r in authority(s)["required_reviewers"]]
        blocks=[why for _,why in stand if why]
        if blocks: raise SystemExit("not every required reviewer agrees: "+"; ".join(blocks)+(f"; {STRICT_SIGNOFF}" if strict else ""))
        if snapshot_on(s): snapshot_close_check(mb,s,[m for m,_ in stand])
        return None
    peer=latest_decision(mb,s,the_peer(s,role)); why=agreement_problem(s,peer)
    if why and strict:
        raise SystemExit("peer's latest decision is not a strict AGREE: "+(f"{decision_text(peer)}: {why}" if peer else "there is none yet")
                         +f"; {STRICT_SIGNOFF}")
    if why: raise SystemExit("peer's latest decision is not an AGREE verdict")
    # Sequence alone is not enough. `post` reads the session to stamp a message,
    # then appends outside the mailbox lock, so a verdict composed against the
    # previous work unit can land AFTER the boundary sampled verdict_floor:
    # higher sequence, wrong unit, and it would authorize a close on work it was
    # never about. Every message already carries the unit it was written under;
    # that stamp is the discriminator, and sequence only orders within a unit.
    if peer.get("unit_id")!=s.get("unit_id"):
        raise SystemExit(f"peer's AGREE was given on work unit {peer.get('work_unit')!r} ({peer.get('unit_id')}), not the current {s.get('work_unit')!r} ({s.get('unit_id')}); a fresh verdict is required")
    floor=int((s.get("verdict_floor") or {}).get(the_peer(s,role),0))
    if int(peer.get("seq",0))<=floor or other_epoch(s,peer):
        raise SystemExit("peer's AGREE predates the last unit boundary or resume; the review was invalidated and a new verdict is required")
    if snapshot_on(s): snapshot_close_check(mb,s,[peer])
    return peer

def host_usage(a):
    """Record this host's usage before a unit closes, when the user enabled it
    ({"host_usage": true} in <user config>/pair-programming/usage/config.json).
    Best effort: a failure warns and never blocks the close."""
    if os.environ.get("PAIR_HOST_USAGE")=="off" or not getattr(a,"role",None): return
    env=os.environ.get("PAIR_USAGE_DIR")
    if env: d=Path(env)
    elif os.name=="nt" and os.environ.get("APPDATA"): d=Path(os.environ["APPDATA"])/"pair-programming"/"usage"
    else:
        x=os.environ.get("XDG_CONFIG_HOME"); d=(Path(x) if x and os.path.isabs(x) else Path.home()/".config")/"pair-programming"/"usage"
    try: on=(json.loads((d/"config.json").read_text(encoding="utf-8")) or {}).get("host_usage") is True
    except (OSError,ValueError,AttributeError): on=False
    if not on: return
    argv=[sys.executable,str(Path(__file__).resolve().parent/"host-usage.py")]+(["--repo",a.repo] if a.repo else [])+["record","--role",a.role]
    try: r=subprocess.run(argv,capture_output=True,text=True,timeout=120,env=dict(os.environ,PAIR_HOST_USAGE="off"))
    except (OSError,subprocess.TimeoutExpired) as ex: print(f"HOST_USAGE_FAILED {ex}",file=sys.stderr); return
    if r.returncode: print(f"HOST_USAGE_FAILED {(r.stderr or r.stdout).strip()[:300]}",file=sys.stderr)

# --- brief ------------------------------------------------------------------------
#
# What a fresh host session needs to take over: read-only, from records that
# already exist. The review it reports is the one a close would accept now, or
# the one the last close did accept, rebuilt from that unit's archived record.

BRIEF_MAX=40
# `<sha256[:12]> <path>`, or sha256sum's binary form `<sha256[:12]> *<path>`.
FINGERPRINT=re.compile(r"^\s*([0-9a-f]{12})\s+\*?(\S.*?)\s*$",re.M)

def fingerprints(m):
    return [(h,p) for h,p in FINGERPRINT.findall((m or {}).get("body") or "")]

def find_message(mb,s,mid):
    role=(mid or "").split(":")[0]
    if role not in participants(s): return None
    return next((m for m in journal_rows(mb,s,role) if (m.get("msg_id") or f"{m.get('role')}:{m.get('seq')}")==mid),None)

def msg_ref(mb,s,m):
    rel=mb.journal(s,m.get("role")).relative_to(mb.repo).as_posix()
    return f"{rel}#{m.get('seq')}"

def mid_of(m): return m.get("msg_id") or f"{m.get('role')}:{m.get('seq')}"

def manifest_value(repo,s,path):
    """The current sha256[:12] of a reviewed path, or why there is none. The
    snapshot's own policy: links are never followed and nothing outside the
    tree, or inside the mailbox, is read."""
    names={c.get("name") for c in (s.get("companions") or [])}
    if ":" in path and path.split(":",1)[0] in names: return "companion"
    pp=Path(path)
    if pp.is_absolute() or pp.drive or pp.root or ".." in pp.parts: return "refused"
    if in_mailbox(repo,pp): return "refused"
    v=entry_value(repo,path)
    if v=="gone": return "missing"
    if re.fullmatch(r"[0-9a-f]{64}",v): return v[:12]
    return "link" if v.startswith("link:") else v

def in_mailbox(repo,rel):
    """Whether repo/rel is, or is inside, the mailbox, by any spelling: the
    resolved path (which follows parent links and, on Windows, canonicalises
    case, short names and trailing dots) and each existing ancestor compared
    by file identity, not by name."""
    nc=os.path.normcase; base=Path(repo); mbox=base/PAIR_DIR
    try:
        real=(base/rel).resolve(); mreal=mbox.resolve()
    except OSError: return True
    if nc(str(real))==nc(str(mreal)) or nc(str(mreal)) in {nc(str(p)) for p in real.parents}: return True
    if not mbox.exists(): return False
    for anc in [base/rel,*(base/rel).parents]:
        if anc==base or base not in anc.parents: break
        try:
            if anc.exists() and os.path.samefile(anc,mbox): return True
        except OSError: return True
    return False

def standing_review(mb,s):
    """The current unit's agreeing decisions, or None: the same reads a close makes."""
    owner=s["owner"]
    if len(participants(s))>2:
        stand=[reviewer_standing(mb,s,r) for r in authority(s)["required_reviewers"]]
        if not stand or any(why for _,why in stand): return None
        return [m for m,_ in stand]
    peer=latest_decision(mb,s,the_peer(s,owner))
    if not peer or agreement_problem(s,peer) or peer.get("unit_id")!=s.get("unit_id"): return None
    if int(peer.get("seq",0))<=int((s.get("verdict_floor") or {}).get(the_peer(s,owner),0)) or other_epoch(s,peer): return None
    return [peer]

def accepted_review(mb,s,u):
    """The decisions closed unit u's close read, rebuilt from its record: each
    required reviewer's latest decision stamped with u, above u's opening floor,
    of the review epoch u closed under when the record has one, and no later
    than its close. None when one of them is not an agreement."""
    reviewers=(u.get("authority") or {}).get("required_reviewers") or [r for r in participants(s) if r!=u.get("owner")][:1]
    floor=u.get("verdict_floor") or {}; out=[]
    for r in reviewers:
        last=None
        for m in journal_rows(mb,s,r):
            if m.get("unit_id")!=u.get("unit_id") or int(m.get("seq",0))<=int(floor.get(r,0)) or (m.get("at") or "")>(u.get("closed_at") or ""): continue
            if "review_epoch" in u and other_epoch(s,m,u["review_epoch"]): continue
            if m.get("kind") in DECISION_KINDS or m.get("expect_reply"): last=m
        if not last or agreement_problem(s,last): return None
        out.append(last)
    return out

def bounded(lines,more):
    return lines if len(lines)<=BRIEF_MAX else lines[:BRIEF_MAX]+[more(len(lines)-BRIEF_MAX)]

def review_brief(mb,s):
    """(lines, reviewed paths) for the review a close accepts now, else the one
    the last close accepted."""
    repo=mb.repo; units=s.get("units") or []
    agrees=standing_review(mb,s); unit=s; source="standing"
    if agrees is None and units:
        unit=units[-1]; agrees=accepted_review(mb,s,unit); source="reconstructed"
    if agrees is None:
        return [f"REVIEWED none unit={unit_label(unit.get('work_unit'),unit.get('unit_id'))}"+(" source=reconstructed status=unknown" if unit is not s else "")],set()
    ulabel=unit_label(unit.get("work_unit"),unit.get("unit_id"))
    head=f"REVIEWED unit={ulabel} source={source} verdict={','.join(mid_of(m) for m in agrees)}"
    rv=s.get("review") if unit is s and snapshot_on(s) else None
    if unit is s and snapshot_on(s):
        # The close's own check, so the brief never calls current what
        # `complete` would refuse.
        try: snapshot_close_check(mb,s,agrees); why=None
        except SystemExit as ex: why=str(ex)
        except OSError as ex: why=f"REVIEW_SNAPSHOT_UNREADABLE {ex}"
        code=(re.match(r"REVIEW_SNAPSHOT_([A-Z]+)",why or "") or [None,"current"])[1].lower() if why else "current"
        if not rv: return [head+f" status={code}"],set()
        lines=[head+f" request={rv['request']} digest={rv['digest']} status={code} files={sum(len(t) for t in (rv.get('trees') or {}).values())}"]
        m=re.search(r" paths=(\S+)",why or "")
        body=[f"  {code} {p}" for p in (m.group(1).split(",") if m else [])]
        return lines+bounded(body,lambda k:f"  MORE {k} paths: run complete to see them all"),{p for t in (rv.get("trees") or {}).values() for p in t}
    m=agrees[0]; fp=fingerprints(m); src=m
    if not fp:
        req=find_message(mb,s,m.get("reply_to")) if m.get("reply_to") else None
        if req and fingerprints(req): fp,src=fingerprints(req),req
    lines=[head+f" files={len(fp)} manifest={msg_ref(mb,s,src) if fp else 'none'}"]
    body=[]
    for h,p in fp:
        v=manifest_value(repo,s,p)
        body.append(f"  {h} {p} "+("same" if v==h else "changed" if re.fullmatch(r"[0-9a-f]{12}",v) else v))
    return lines+bounded(body,lambda k:f"  MORE {k} manifest lines in {msg_ref(mb,s,src)}"),{p for _,p in fp}

def brief_lines(mb,s,role):
    repo=mb.repo; units=s.get("units") or []
    rl="driver" if role==s["driver"] else "navigator"
    out=[f"BRIEF session={s['session_id']} role={role} as={rl} owner={s['owner']} phase={s['phase']} "
         f"work={unit_label(s.get('work_unit'),s.get('unit_id'))} closed={len(units)}"]
    task=" ".join(str(s.get("task") or "").split())
    out.append("TASK "+(task[:300]+" …" if len(task)>300 else task))
    for u in units[-5:]: out.append(f"CLOSED_UNIT {unit_label(u.get('work_unit'),u.get('unit_id'))} closed_at={u.get('closed_at')} head={u.get('closed_head')}")
    if schema(s)==2 and len(participants(s))>2:
        for mid,e in sorted(waiting_map(s).items()):
            out.append(f"WAITING {mid} {e.get('kind')} from={e.get('from')} pending={','.join(e.get('pending') or []) or '-'}")
    elif isinstance(s.get("waiting"),dict):
        w=s["waiting"]; out.append("WAITING "+" ".join(f"{k}={v}" for k,v in sorted(w.items()) if isinstance(v,(str,int))))
    if schema(s)==1:
        x=unacked_range(mb,s,role)
        if x: out.append(f"UNACKED #{x[0]}..#{x[1]}")
    else:
        u=unacked_v2(mb,s,role)
        if u: out.append("UNACKED "+",".join(f"{snd}:{a}..{snd}:{b}" for snd,a,b in u))
    rb,reviewed=review_brief(mb,s)
    out+=rb
    try:
        tracked,dirty=changed_paths(repo,s.get("base_head") or "UNBORN",s.get("vcs") or mailbox_vcs(repo),mb.manifest(s))
        since=sorted({x for x in tracked+dirty if x and x!=PAIR_DIR and not x.startswith(PAIR_DIR+"/")}-reviewed)
    except (SystemExit,OSError): since=None
    if since is None: out.append("CHANGED_SINCE unknown")
    elif since: out+=bounded([f"CHANGED_SINCE {p}" for p in since],lambda k:f"CHANGED_SINCE MORE {k}: run git status")
    return out

def brief(a):
    mb=MB(root(a.repo)); s=mb.active()
    if not s or s.get("status")=="parked": print("NO_ACTIVE_SESSION",file=sys.stderr); return 1
    if a.role not in participants(s): raise SystemExit(f"role not in active session (participants: {', '.join(participants(s))})")
    binding_notice(mb,s,a.role)
    print("\n".join(brief_lines(mb,s,a.role))); return 0

def next_unit(a):
    """Close the current work unit and open the next one, atomically.

    A session used to hold exactly one task, so a second piece of work meant
    complete + start: a new mailbox, a new journal, and the pairing's continuity
    thrown away for nothing. This is that boundary without the teardown.

    It is deliberately one operation rather than a close followed by an open.
    Two steps leave a window in which the session is active with no current unit
    and an undefined phase — a state nothing else in the harness knows how to
    read, reachable by any crash between them.

    Preconditions are part of the contract, not defensive coding. Only the
    current owner may cross the boundary, and not while a handoff is pending:
    `--role` is a protocol claim rather than authentication (invariant 4), so
    membership alone would let the navigator retire the driver's work unit out
    from under it. And the peer's AGREE is required for the same reason
    `complete` requires it — the unit is being closed either way."""
    repo=root(a.repo); mb=MB(repo); task=body(a).strip()
    if not task: raise SystemExit("the next work unit needs a task")
    host_usage(a)
    with Lock(mb.lock):
        s=require(mb,a.role)
        if s["owner"]!=a.role: raise SystemExit("only the current owner may open the next work unit")
        if s.get("handoff"): raise SystemExit("a handoff is pending; settle ownership before opening the next work unit")
        # Validated before anything changes: a refused declaration leaves the
        # unit open exactly as it was. Without --advisers the new unit keeps the
        # current advisers, re-checked against the current owner.
        adv=getattr(a,"advisers",None)
        if standby_on(s):
            if adv is not None: raise SystemExit("--advisers is refused in a standby-seat session: the reviewer seat and the standby carry over")
            auth=dict(s["authority"])
        else:
            if adv is None: adv=",".join(authority(s)["advisers"])
            auth=declare_authority(participants(s),s["owner"],adv)
        peer_agreed(mb,s,a.role)
        done=s.get("units") or []
        done.append({"work_unit":s["work_unit"],"unit_id":s.get("unit_id"),
                     "task":s["task"],"opened_at":s.get("unit_opened_at") or s.get("created_at"),"closed_at":now(),
                     "base_head":s.get("base_head"),"base_status":s.get("base_status"),
                     "companions":s.get("companions"),
                     "verdict_floor":s.get("verdict_floor"),"closed_head":resolve_head(repo),
                     **({"owner":s["owner"],"authority":{k:authority(s)[k] for k in ("required_reviewers","advisers")},
                         "review_epoch":review_epoch(s)} if schema(s)==2 else {})})
        s["units"]=done
        s["task"]=task; s["work_unit"]=a.work_unit or slug(task); s["unit_opened_at"]=now()
        s["unit_id"]=f"{len(done)+1}-"+uuid.uuid4().hex[:8]
        # One scan per tree here too — the boundary must not be described by one
        # scan and reviewed against another.
        q,rows=snap_rows(repo); crows={}
        s["base_head"]=q["head"]; s["base_status"]=q["status"]
        # Re-base the companions on the same boundary. The declaration itself is
        # NOT reloaded: it was frozen at `start`, and a boundary that quietly
        # picked up an edited config would widen the write scope at the very
        # moment review standing is being reset.
        # `.get`, not `[k]`: "vcs" is absent from every companion frozen before
        # no-VCS mode existed, and `snap` reads a missing one as Git — which is
        # what those sessions are.
        s["companions"]=snap_companions([{k:c.get(k) for k in ("name","spec","root","vcs","mkey","write","why")} for c in (s.get("companions") or [])],crows)
        # Re-base the manifests too, under the NEW unit id, from those same rows.
        # The finished unit keeps its own, so a later audit of it still has
        # something to diff against.
        if rows is not None: write_manifest(mb.manifest(s),rows)
        for i,r in crows.items(): write_manifest(mb.manifest(s,ckey(s["companions"][i],i)),r)
        # The boundary invalidates review standing exactly as `resume` does, and
        # by the same mechanism: an AGREE earned on the finished unit says nothing
        # about the one starting now. Sequence, not timestamp — sequence is
        # per-role monotonic and two messages can share a wall-clock second.
        invalidate(mb,s)
        if schema(s)==2: s["authority"]=auth
        s.pop("review",None)
        s["phase"]="huddle"; s["waiting"]=None; settle_status(s); s["updated_at"]=now(); mb.save(s)
    print(f"NEXT_UNIT session={s['session_id']} work={s['work_unit']} closed={done[-1]['work_unit']} units={len(done)+1}")
    print("REVIEW_INVALIDATED phase=huddle; a new peer AGREE is required before the next boundary or complete")
    if getattr(a,"brief",False):
        cur=mb.active()
        if cur and cur["session_id"]==s["session_id"]: print("\n".join(brief_lines(mb,cur,a.role)))
    return 0

def complete(a):
    mb=MB(root(a.repo))
    host_usage(a)
    # Validate and close under one lock, on one session object. Re-reading
    # mb.active() inside the lock — as this did — closes whatever is current
    # rather than what was checked, so a park/start/resume landing between the
    # two steps let an AGREE for session A close session B.
    with Lock(mb.lock):
        s=require(mb,a.role)
        if s["owner"]!=a.role: raise SystemExit("only current owner may close")
        # The same precondition as `next-unit` (spec U-3): ownership is unsettled
        # while an offer stands, and closing over it left the session completed
        # with the handoff still recorded.
        if s.get("handoff"): raise SystemExit("a handoff is pending; settle ownership before completing the session")
        peer_agreed(mb,s,a.role)
        s["status"]="completed"; s["phase"]="complete"; s["waiting"]=None; s["updated_at"]=now(); mb.save(s)
    print(f"COMPLETED session={s['session_id']}"); return 0

def scan_sessions(mb,strict=False):
    """Every session on disk, keyed by its **directory name**.

    One scan, two callers. Keyed by the directory and never by the `session_id`
    inside the JSON: that file is ordinary on-disk state, so a corrupt or hostile
    traversal-shaped id would otherwise pass a membership check and then be
    rebuilt into a path pointing somewhere else.

    `strict` is what the purge uses. A reader that only wants to list parked work
    can skip anything it cannot parse; a command that is about to delete and then
    decide "this mailbox is finished" cannot, because every entry it silently
    skipped is state that survives while the ignore rule protecting it is
    removed. In strict mode the unreadable, the unexpected, and the linked all
    raise before anything is touched."""
    base=mb.base/"sessions"; out={}
    if reparse(base):
        if strict: raise SystemExit(f"refusing to purge through a linked sessions directory: {base}")
        return out
    if not base.is_dir():
        if os.path.lexists(base):
            if strict: raise SystemExit(f"{base} exists but is not a directory; refusing to purge around it")
        return out
    for d in sorted(base.iterdir()):
        if reparse(d):
            if strict: raise SystemExit(f"refusing to purge around a linked entry: {d}")
            continue
        if not d.is_dir():
            if strict: raise SystemExit(f"unexpected file in the sessions directory: {d}")
            continue
        # A session that cannot be read is skipped by a tolerant caller and
        # refused by a strict one. Listing what can be resumed must not fail
        # because some unrelated directory holds malformed JSON; deleting must
        # not proceed past state it could not understand.
        why=None
        try:
            try: sf=session_file(d)
            except SystemExit:
                if strict: raise
                continue
            sj=json.loads(sf.read_text(encoding="utf-8"))
        except FileNotFoundError:
            sj=None; why="has no session.json"
        except (json.JSONDecodeError,UnicodeDecodeError,OSError) as e:
            sj=None; why=f"has an unreadable {sf.name} ({type(e).__name__})"
        if not isinstance(sj,dict):
            # Every non-object outcome gets a reason, including a valid `null`
            # or a list — those parse cleanly and so reach here with none set.
            if why is None: why=f"has a session.json holding {type(sj).__name__}, not an object"
            if strict: raise SystemExit(f"session directory {d.name!r} {why}; refusing to purge around it")
            continue
        if sj.get("session_id")!=d.name:
            # Tolerant means tolerant here as well: a listing should survive one
            # inconsistent neighbour. Deleting must not, because a stored id that
            # disagrees with its directory is exactly the state a rebuilt path
            # would resolve somewhere unintended.
            if strict: raise SystemExit(f"session directory {d.name!r} holds id {sj.get('session_id')!r}; refusing to act on mismatched mailbox state")
            continue
        out[d.name]=sj
    return out

def parked_sessions(mb):
    """The parked subset. Tolerant by design — listing what can be resumed should
    not fail because some unrelated entry is unreadable."""
    return {k:v for k,v in scan_sessions(mb).items() if v.get("status")=="parked"}

def reparse(p):
    """True for a symlink, junction, or mount point - and true when we cannot tell.

    A scoped delete that follows one of these stops being scoped, so this fails
    **closed**: a stat that errors returns True, refusing the operation, rather
    than reporting "not a link" about a path it could not read. Windows junctions
    are caught by the reparse-point attribute (present since 3.5) rather than
    `Path.is_junction`, which would impose a 3.12 floor for no gain."""
    try:
        if p.is_symlink(): return True
        st=p.lstat()
        if bool(getattr(st,"st_file_attributes",0) & 0x400): return True  # FILE_ATTRIBUTE_REPARSE_POINT
        try:
            if p.is_mount(): return True
        except (OSError,ValueError,AttributeError): return True
        return False
    except FileNotFoundError: return False
    except (OSError,ValueError): return True

def rmtree_no_links(p,keep=frozenset()):
    """Delete a tree, refusing to descend through any reparse point.

    `reparse` is asked before `is_dir`, always: `is_dir()` on a link stats its
    *target*, which is the step the no-follow contract says never happens. And a
    link that appears between preflight and here is refused rather than unlinked
    — preflight said this tree was safe, so anything new in it is a surprise, and
    surprises during a delete are not resolved by deleting them.

    Files in `keep` stay, and so does every directory above one: a purge's own
    held role locks, which go only when it releases them."""
    if reparse(p): raise SystemExit(f"refusing to delete through a link: {p}")
    for child in sorted(p.iterdir()):
        if reparse(child): raise SystemExit(f"a link appeared under {p} after preflight: {child}; nothing further was deleted")
        if child in keep: continue
        if child.is_dir(): rmtree_no_links(child,keep)
        else: child.unlink()
    if not any(p in k.parents for k in keep): p.rmdir()

def check_deletable(p):
    """Raise before anything is removed if this tree cannot be safely deleted."""
    if reparse(p): raise SystemExit(f"refusing to delete through a link: {p}")
    for child in sorted(p.iterdir()):
        if reparse(child): raise SystemExit(f"refusing to delete through a link: {child}")
        if child.is_dir(): check_deletable(child)

def hold_role_locks(d):
    """Every role lock of session directory `d`, held for a purge (L-6: taken
    after the state lock). Every role this build knows, not the record's own
    list: a delete does not trust the record it is deleting. A session with no
    journal directory has no writer to wait for, and a linked one is refused by
    the delete itself, so nothing is created through it here."""
    held=[]
    if reparse(d) or reparse(d/"journal"): return held
    try:
        for r in PARTICIPANTS:
            lk=Lock(d/"journal"/f"{r}.lock",make=False)
            try: lk.__enter__()
            except Gone: break
            held.append(lk)
    except BaseException:
        release_after_failure(held); raise
    return held

def release(locks):
    """Release every lock in `locks`, and return the ones that did not go
    cleanly, as "<lock file> (<why>)". One failure must not leave the rest
    held. A lock whose directory became a link since it was taken is only
    closed: nothing is deleted through a link."""
    bad=[]
    for lk in locks:
        try:
            if reparse(lk.p.parent) or reparse(lk.p.parent.parent):
                os.close(lk.fd); lk.fd=None; bad.append(f"{lk.p} (its directory became a link; the lock file was left)"); continue
            lk.__exit__()
        except OSError as e: bad.append(f"{lk.p} ({e.strerror or e})")
    return bad

def release_after_failure(locks):
    """`release` while another failure is on its way out: a lock that would not
    go is named on stderr, so the failure being raised stays the one reported."""
    bad=release(locks)
    if bad: print("could not release "+"; ".join(bad),file=sys.stderr)

def rmdir_settled(p,wait=10):
    """Remove the emptied directory `p`. A writer that takes a role lock the
    purge has just released finds no record, refuses, and removes its lock file
    again; wait for that, bounded as `Lock` is, rather than leave a directory
    without a record behind."""
    end=time.monotonic()+wait
    while True:
        try: p.rmdir(); return
        except FileNotFoundError: return
        except OSError as e:
            if time.monotonic()>=end:
                raise SystemExit(f"could not remove {p} after releasing its role locks ({e.strerror or e}); the session "
                                 "record is already gone, so `orphans --remove` clears what is left") from None
            time.sleep(.05)

def sharing_worktrees(repo):
    """Other worktrees that resolve the same info/exclude as this one.

    A linked worktree reaches info/exclude through the common directory, so the
    file is shared state. Whether *this* tree still has a mailbox says nothing
    about the others', and removing a shared rule on that basis would un-ignore
    someone else's live one.

    No-VCS mode has no worktrees and no shared exclude file, so the answer is
    empty rather than unknown."""
    if mailbox_vcs(repo)=="none": return []
    mine=exclude_path(repo)
    out=[]
    blocks=git(repo,"worktree","list","--porcelain",check=False).splitlines()
    for line in blocks:
        if not line.startswith("worktree "): continue
        w=Path(line[len("worktree "):]).resolve()
        if w==repo: continue
        try:
            if exclude_path(w)==mine: out.append(w)
        except SystemExit: pass
    return out

def at_lines(idx):
    """"line 7" / "lines 7, 12" — so every reported candidate is locatable."""
    return "line "+str(idx[0]+1) if len(idx)==1 else "lines "+", ".join(str(i+1) for i in idx)

def purge(a):
    """Reclaim mailbox state without destroying anything still load-bearing.

    Nothing removed `.pair-programming/` before this, so every repository ever
    paired on kept its sessions and its ignore rule forever. The reason it is not
    a simple delete is that this mailbox is an archive, not one session's scratch:
    `abandon` deliberately keeps journals readable through `transcript`, and a
    parked session is resumable work. So the selector is explicit, the default is
    a dry run, and only terminal sessions are eligible.

    The ignore rule is only removed when this tool can prove it wrote it. A rule
    without our marker beside it may be the user's own, and silently un-ignoring
    a directory in someone else's repository is worse than leaving a stale line."""
    repo=root(a.repo); mb=MB(repo)
    if not (a.session or a.all_closed): raise SystemExit("pass --session <id> or --all-closed; purge does not guess a target")
    # Link question first, here too. Asking is_dir() first follows a mailbox
    # symlink once before refusing it, and reports a broken one as "no mailbox"
    # rather than as the thing to refuse.
    if reparse(mb.base): raise SystemExit(f"refusing to touch a linked mailbox: {mb.base}")
    if not mb.base.is_dir(): raise SystemExit("no mailbox here")
    with Lock(mb.lock):
        known=scan_sessions(mb,strict=True)
        if a.session:
            # Membership in the scanned map, never a path built from the argument,
            # so an unknown id and a traversal-shaped one fail the same way.
            if a.session not in known: raise SystemExit(f"unknown session {a.session!r}")
            targets={a.session:known[a.session]}
        else:
            targets={k:v for k,v in known.items() if v.get("status") in TERMINAL}
        # A session written under rules this build does not speak may not mean
        # "finished" by the same word; deleting it on a guess is not undoable.
        for k,v in targets.items(): check_session(v,f"session {k}",envelope_of(mb.base/"sessions"/k))
        keep=[]
        for k,v in sorted(known.items()):
            st=v.get("status")
            if k in targets and st not in TERMINAL:
                raise SystemExit(f"session {k} is {st}; only completed or abandoned sessions may be purged"
                                 + (" — resume it and abandon it first" if st=="parked" else ""))
            if k not in targets: keep.append((k,st))
        if not targets: raise SystemExit("nothing to purge; no completed or abandoned session found")
        # Preflight the whole selected forest before touching anything. The walk
        # used to discover a problem partway through and leave earlier sessions
        # already deleted — a half-purge that no dry run predicted.
        for k in sorted(targets):
            d=mb.base/"sessions"/k
            if not os.path.lexists(d): continue
            if reparse(d): raise SystemExit(f"refusing to purge a linked target: {d}")
            check_deletable(d)
        ptr=mb.base/"active.json"
        # lexists, not exists: a broken symlink fails exists() while very much
        # being present, and it is also precisely the shape we refuse to follow.
        ptr_exists=os.path.lexists(ptr)
        if ptr_exists and reparse(ptr): raise SystemExit(f"refusing to purge around a linked pointer: {ptr}")
        # Presence, not parsed truthiness. `readj(...) or {}` treated an empty
        # object, a `null`, or an unreadable pointer as absent, so `last` went
        # true and the ignore rule was removed while the pointer survived.
        # An unreadable pointer is still a pointer. Parseability only decides
        # whether we can tell it names a session being removed; presence alone
        # decides whether the mailbox still holds state. Letting the decode error
        # escape turned "there is something here I cannot read" into a traceback.
        cur=None
        if ptr_exists:
            try: cur=readj(ptr)
            except (json.JSONDecodeError,UnicodeDecodeError,OSError): cur=None
        # A close interrupted between its record and its pointers (S-7) leaves
        # a sentinel, and perhaps a schema-2 pointer, naming a terminal session.
        # They go with it: left behind, they name a record that no longer exists.
        raw=""
        if ptr_exists and cur is None:
            try: raw=read_text_retry(ptr) or ""
            except (UnicodeDecodeError,OSError): raw=""
        named=raw[len(SENTINEL_PREFIX):].split(":",1)[0].strip() if raw.startswith(SENTINEL_PREFIX) else None
        ptr2=mb.base/ACTIVE_V2
        if os.path.lexists(ptr2) and reparse(ptr2): raise SystemExit(f"refusing to purge around a linked pointer: {ptr2}")
        try: cur2=readj(ptr2)
        except (json.JSONDecodeError,UnicodeDecodeError,OSError): cur2=None
        drop_ptr2=isinstance(cur2,dict) and cur2.get("session_id") in targets
        drop_ptr=(isinstance(cur,dict) and cur.get("session_id") in targets) or named in targets
        # No-VCS mode never wrote an ignore rule, so there is none to find, none
        # to share with a linked worktree, and none to remove. The whole branch
        # is skipped rather than made to answer about a file that does not exist.
        novcs=mailbox_vcs(repo)=="none"
        if not novcs:
            ex=exclude_path(repo)
            if os.path.lexists(ex) and reparse(ex):
                raise SystemExit(f"info/exclude is a link ({ex}); refusing to purge, because removing the rule would rewrite whatever it points at")
        owned_lines,unowned_lines=([],[]) if novcs else exclude_state(repo); marked=bool(owned_lines)
        # `last` decides whether the shared ignore rule goes, so it must mean
        # "this mailbox is finished", not "the sessions I indexed are gone".
        # Anything still living here keeps the rule — including a pointer we are
        # not removing, even one naming nothing we recognise: a dangling
        # active.json is retained state, and ignoring it would drop the rule while
        # the container survived.
        # VCS_FILE is this tool's own bookkeeping, not retained user state. Left
        # in the stray list it would make `last` permanently false, and the
        # container would survive every complete teardown.
        stray=[q.name for q in mb.base.iterdir() if q.name not in ("sessions",".state.lock","active.json",VCS_FILE) and not (drop_ptr2 and q.name==ACTIVE_V2)]
        if ptr_exists and not drop_ptr: stray.append("active.json")
        plan=[f"  purge  {k}  ({v.get('status')}, work={v.get('work_unit')})" for k,v in sorted(targets.items())]
        plan+=[f"  keep   {k}  ({st})" for k,st in keep]
        if drop_ptr: plan.append("  clear  active.json (it points at a session being purged)")
        last = not keep and not stray
        # Decide the shared-rule question HERE, not at apply time, or the dry run
        # promises a removal that apply then declines — a preview that does not
        # preview. One decision, reported and then executed.
        shared=sharing_worktrees(repo) if (last and marked) else []
        if stray: plan.append(f"  keep   {PAIR_DIR}/ still holds state that is not being removed: {', '.join(sorted(stray)[:5])}")
        # Each candidate gets its own line. "The ignore rule" was ambiguous the
        # moment a file could hold two.
        if last and marked and not shared: plan.append(f"  remove this tool's marker/rule pair at info/exclude {at_lines(owned_lines)}")
        elif last and marked and shared: plan.append(f"  KEEP this tool's marker/rule pair at {at_lines(owned_lines)} — info/exclude is shared with "+", ".join(str(x) for x in shared[:3]))
        elif not last and marked: plan.append(f"  keep this tool's marker/rule pair at {at_lines(owned_lines)}; sessions remain")
        if unowned_lines:
            plan.append(f"  KEEP the ignore rule at info/exclude {at_lines(unowned_lines)}"
                        +" — not the exact line this tool writes, so it may be yours")
        if last: plan.append(f"  remove {PAIR_DIR}/ if nothing else remains in it")
        # Said rather than left to inference. The Git wording above is absent in
        # this mode, and silence would read as "the rule was handled".
        if novcs: plan.append("  n/a    no ignore-rule bookkeeping: this mailbox has no version control, so none was ever written")
        if not a.apply:
            print("DRY_RUN (nothing was changed; re-run with --apply)"); print("\n".join(plan)); return 0
        # Every target's role locks, under the state lock (L-6 allows that
        # order) and all before anything is removed. A post that holds one
        # finishes its append first; one that takes one afterwards finds its
        # record gone and refuses (`MB.role_locked`). Without them a post in
        # flight rebuilt the purged session directory as an orphan.
        fences={}
        try:
            for k in sorted(targets): fences[k]=hold_role_locks(mb.base/"sessions"/k)
            # Pointer first. `active()` dereferences it, so a crash between the two
            # leaves session directories with no pointer, which reads as a clean "no
            # active session". The other order would leave the pointer naming a
            # directory that is gone — a dangling reference every command follows.
            for gone in ([ptr2] if drop_ptr2 else [])+([ptr] if drop_ptr else []):
                try: gone.unlink()
                except FileNotFoundError: pass
            for k in sorted(targets):
                d=mb.base/"sessions"/k
                if not os.path.lexists(d): continue
                # Re-ask at delete time. A target swapped for a link after preflight
                # is the whole reason the no-follow rule exists, and `is_dir()` here
                # would follow it. A link to a *file* must refuse too, not be quietly
                # skipped while teardown carries on and declares the mailbox finished.
                if reparse(d): raise SystemExit(f"{d} became a link after preflight; nothing further was deleted")
                if not d.is_dir(): raise SystemExit(f"{d} is no longer a directory; nothing further was deleted")
                # The held lock files outlast the rest of the session, its record
                # included; they go by their own release, their directory after.
                rmtree_no_links(d,keep={lk.p for lk in fences[k]})
                bad=release(fences.pop(k))
                if bad: raise SystemExit(f"could not release {'; '.join(bad)}; the session record is already gone, "
                                         "so `orphans --remove` clears what is left")
                rmdir_settled(d/"journal"); rmdir_settled(d)
        except BaseException:
            release_after_failure([lk for held in fences.values() for lk in held]); raise
        removed_rule=False
        if last and marked:
            # info/exclude can be shared: a linked worktree resolves it through
            # GIT_COMMON_DIR, so "this tree has no mailbox left" is not "no tree
            # has one". Removing the rule here would un-ignore a sibling
            # worktree's live mailbox.
            if shared:
                print(f"KEPT_IGNORE_RULE this tool's marker/rule pair at info/exclude {at_lines(owned_lines)} — shared with "
                      +", ".join(str(o) for o in shared[:3])
                      +"; another worktree may still have a mailbox, so it was left in place")
            else:
                remove_exclude(repo); removed_rule=True
    if last:
        # Outside the lock: the lock file itself lives in the container, so the
        # emptiness test can only be honest once it is gone. Drop the now-empty
        # sessions/ directory first — leaving it behind kept the container alive
        # and made a complete teardown look like a partial one.
        try:
            sd=mb.base/"sessions"
            if not reparse(sd) and sd.is_dir() and not any(sd.iterdir()): sd.rmdir()
            # The backend marker goes with the container, and only with it: it is
            # what tells the next command which mode this mailbox is in, so it
            # must outlive every session that is not the last one.
            vf=mb.base/VCS_FILE
            if os.path.lexists(vf) and not reparse(vf) and not any(q for q in mb.base.iterdir() if q.name!=VCS_FILE): vf.unlink()
            if not reparse(mb.base) and not any(mb.base.iterdir()): mb.base.rmdir()
        except (FileNotFoundError,OSError): pass
    print(f"PURGED sessions={len(targets)} kept={len(keep)}"+(f" ignore_rules_removed={len(owned_lines)}" if removed_rule else ""))
    if novcs: print("NO_IGNORE_RULE this mailbox has no version control, so none was ever written and none was removed")
    # The run names every candidate it kept, not only the ones it removed —
    # otherwise "reports every rule it found" was true of the preview and false
    # of the thing that actually happened.
    if marked and not removed_rule and not shared:
        print(f"KEPT_IGNORE_RULE this tool's marker/rule pair at info/exclude {at_lines(owned_lines)} — sessions remain, so it is still needed")
    if unowned_lines:
        print(f"KEPT_IGNORE_RULE info/exclude {at_lines(unowned_lines)} holds /{PAIR_DIR}/ but not the exact line this tool writes; it may be yours, so it was left alone")
    return 0

def exclude_state(repo):
    """(line indices of pairs this tool wrote, line indices of rules it did not).

    Both lists, because a file can contain any number of each and every caller
    has to say what it did with all of them."""
    p=exclude_path(repo)
    if not os.path.lexists(p): return [],[]
    lines=p.read_text(encoding="utf-8",errors="replace").splitlines()
    rule="/"+PAIR_DIR+"/"
    # Both kinds are reported, independently, because a file can hold both and
    # the caller has to describe each. Returning only the first match meant a
    # user's indented rule shadowed the exact one this tool had added below it —
    # the purge kept both and leaked ours — and later, once that was fixed, it
    # meant a preserved user rule went unmentioned while we announced removing
    # "the" rule, as if there were only one.
    owned=[]; unowned=[]
    for i in range(len(lines)):
        if i and lines[i-1].rstrip(chr(13)+chr(10)) in TOOL_MARKS and lines[i]==rule:
            owned.append(i)
        elif lines[i].strip()==rule:
            # Ownership needs the exact marker AND the exact line we write: a
            # rule edited even by whitespace is no longer the one the marker
            # vouches for. Not pedantry — a leading space stops Git honouring
            # the rule at all, while a trailing one does not (verified with
            # `git check-ignore`), so "whitespace-only" can be the difference
            # between an ignored mailbox and a tracked one.
            unowned.append(i)
    # Every candidate, because `remove_exclude` removes every owned pair and the
    # caller promises to report each rule it found. Recording only the first of
    # each made that promise false the moment a file held two.
    return owned,unowned

def remove_exclude(repo):
    """Drop our marked rule from info/exclude, atomically, preserving the rest byte for byte.

    This is the user's file. Rewriting it line by line normalized their newline style
    and their final-newline choice as a side effect of deleting two lines we
    added, so the edit works on raw bytes, keeps each surviving line's own
    terminator, and lands through a temp file and a rename so an interruption
    cannot truncate it."""
    p=exclude_path(repo); raw=p.read_bytes(); lines=raw.splitlines(keepends=True)
    def bare(b): return b.decode("utf-8",errors="replace").strip()
    # Both lines are compared exactly, stripping only the terminator. `.strip()`
    # handed a user line that merely wrapped our text in spaces to the purge as
    # tool-written — and the same laxity on the rule claimed a rule the user had
    # edited. Whitespace on the rule is not cosmetic either: a leading space
    # stops Git honouring it, so a "whitespace-only" edit can be the difference
    # between an ignored mailbox and a tracked one.
    def marker_line(b): return b.decode("utf-8",errors="replace").rstrip(chr(13)+chr(10))
    keep=[]; i=0
    while i<len(lines):
        if marker_line(lines[i]) in TOOL_MARKS and i+1<len(lines) and marker_line(lines[i+1])=="/"+PAIR_DIR+"/":
            # We supplied the separator newline on a file that had none, so give
            # it back: strip the terminator from what is now the last line.
            if NO_EOL_NOTE in bare(lines[i]) and keep:
                keep[-1]=keep[-1].rstrip(bytes([13,10]))
            i+=2; continue
        keep.append(lines[i]); i+=1
    mode=p.stat().st_mode
    fd,tmp=tempfile.mkstemp(prefix=p.name+".",suffix=".tmp",dir=p.parent)
    try:
        with os.fdopen(fd,"wb") as f: f.write(b"".join(keep)); f.flush(); os.fsync(f.fileno())
        # mkstemp creates 0600. Replacing the user's file with it would silently
        # tighten (or otherwise change) their permissions as a side effect of
        # deleting two lines.
        # Fail closed. Swallowing this installed mkstemp's 0600 over the user's
        # file and still reported success — a permissions change presented as a
        # two-line deletion.
        try: os.chmod(tmp,mode & 0o7777)
        except OSError as e: raise SystemExit(f"cannot preserve the mode of {p} ({e}); info/exclude was left unchanged")
        if p.read_bytes()!=raw: raise SystemExit("info/exclude changed while it was being edited; nothing was written")
        os.replace(tmp,p)
    finally:
        try: os.unlink(tmp)
        except FileNotFoundError: pass

def park(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True)
        # Remember which status to come back to. Parking a paused session and
        # resuming it as active would silently restore write access that a peer's
        # quota state was withholding — invariant 8, no automatic solo fallback.
        s["parked_from"]=s["status"]; s["status"]="parked"; s["parked_at"]=now()
        s["parked_tree"]=snap(root(a.repo)); s["park_reason"]=getattr(a,"reason",None)
        s["parked_companions"]={c["name"]:snap(Path(c["root"]),c.get("vcs")) for c in (s.get("companions") or [])}
        add_event(s,"parked",a.role,getattr(a,"actor",None))
        s["updated_at"]=now(); mb.save(s)
    print(f"PARKED session={s['session_id']} work={s['work_unit']} from={s['parked_from']}"); return 0

def resume(a):
    repo=root(a.repo); mb=MB(repo); live=snap(repo)
    # Everything that decides WHICH session becomes active happens under the one
    # lock. Checking outside it let a concurrent `start` pass its own locked
    # check, publish session B, and then be silently overwritten here — B
    # orphaned, and the active-session refusal bypassed.
    with Lock(mb.lock):
        cur=mb.active()
        if cur and cur["status"] not in ("completed","abandoned","parked"):
            raise SystemExit(f"active session {cur['session_id']} ({cur['work_unit']}) must be parked or closed first")
        parked=parked_sessions(mb)
        if not parked: raise SystemExit("no parked session")
        if a.session:
            # Membership in the scanned map, never a path built from the argument,
            # so an unknown id and a traversal-shaped one fail the same way.
            if a.session not in parked: raise SystemExit(f"unknown parked session {a.session!r}")
            s=parked[a.session]
        elif len(parked)==1: s=next(iter(parked.values()))
        else:
            raise SystemExit("ambiguous; pass --session <id>:\n"+"\n".join(
                f"  {k} {v['work_unit']} parked_at={v.get('parked_at')}" for k,v in parked.items()))
        check_session(s,f"parked session {s.get('session_id')}",envelope_of(mb.base/"sessions"/s["session_id"]))
        before=s.get("parked_tree") or {}
        # Pointer first, while the target still reads parked. MB.save writes
        # session.json before active.json, so reactivating with it would leave a
        # window where the target says "active" and the pointer still names the
        # old session — an active session nothing can reach, and one the parked
        # scan no longer finds either. Writing the pointer first inverts the
        # failure: a crash here leaves a visible SESSION_PARKED that resume
        # retries cleanly. `active()` reads status through to session.json, so
        # the pointer's own copy is only metadata.
        mb.point(s,status="parked")
        s["status"]=s.pop("parked_from","active"); s.pop("parked_at",None); s.pop("parked_tree",None); settle_status(s)
        comp_before=s.pop("parked_companions",None) or {}
        # Every resume invalidates review standing, not only one that detects a
        # changed tree: a rule that depends on detecting the change can fail to
        # detect it, and the failure mode is an AGREE from before the park
        # authorizing a close over whatever the other task did.
        s["phase"]="implement"
        invalidate(mb,s)
        # The parked interval is not peer silence; leaving `since` alone would fire
        # PEER_STALE the moment the session comes back.
        if s.get("waiting"):
            if schema(s)==1: s["waiting"]["since"]=now()
            else:
                wm=waiting_map(s)
                for e in wm.values(): e["since"]=now()
                s["waiting"]=wm
        add_event(s,"resumed",a.role,getattr(a,"actor",None))
        s["updated_at"]=now(); mb.save(s)
    print(f"RESUMED session={s['session_id']} status={s['status']} work={s['work_unit']}")
    if len(participants(s))>2:
        for r,pz in sorted(pauses(s).items()): print(pause_line(s,r,pz))
    print("REVIEW_INVALIDATED phase=implement; a new peer AGREE is required before complete")
    if live!=before:
        # protocol.md promises a HEAD *and* status delta. Reporting only the head
        # printed "head X -> X" when the change was entirely in the working tree,
        # which reads as no change at all.
        parts=[]
        if live.get("head")!=before.get("head"): parts.append(f"head {before.get('head')} -> {live.get('head')}")
        was=set(before.get("status") or []); is_=set(live.get("status") or [])
        def brief(x): return ", ".join(sorted(x)[:5])+(" ..." if len(x)>5 else "")
        if is_-was: parts.append(f"now: {brief(is_-was)}")
        if was-is_: parts.append(f"no longer: {brief(was-is_)}")
        print("TREE_CHANGED "+"; ".join(parts))
    # The same report per companion. Resume invalidates review standing
    # unconditionally, so this is information rather than the trigger - but a
    # plan record that moved while the session was parked is exactly what the
    # returning pair must know to re-read.
    for c in (s.get("companions") or []):
        was=comp_before.get(c["name"]); live=snap(Path(c["root"]),c.get("vcs"))
        if was and live!=was:
            print(f"COMPANION_CHANGED {c['name']} head {was.get('head')} -> {live.get('head')} dirty {len(was.get('status') or [])} -> {len(live.get('status') or [])}")
    return 0

def review_pending_line(s):
    return (f"REVIEW_PENDING request={s['review']['request']} digest={s['review']['digest']}: an edit now changes the reviewed set; "
            "post a new REVIEW_REQUEST or run review-withdraw")

def cmd_post(a):
    mb=MB(root(a.repo)); b=body(a)
    # Addressing is validated by `MB.post` on the snapshot it appends under.
    # It is checked here too, first, only so that a refused post leaves no
    # acknowledgement behind.
    s0=mb.active()
    if s0 and a.role in participants(s0):
        address(mb,s0,a.role,a.kind,a.expect_reply,a.to,a.reply_to,a.broadcast,forward=a.forward)
    # R-5: every referenced artifact is verified before anything is written.
    refs=artifact_refs(mb,s0,a.artifact) if (s0 and getattr(a,"artifact",None)) else None
    # Validated before the ack, so a post refused for its body cannot leave an
    # acknowledgement behind that no reply ever accompanied.
    if not b.strip(): raise SystemExit("refusing to post an empty message; a body that failed to render is worse than no post, because the peer treats it as a real turn")
    ack_first(mb,a)
    mb.post(a.role,a.kind,b,a.expect_reply,to=a.to,reply_to=a.reply_to,broadcast=a.broadcast,forward=a.forward,
              expect_sid=s0["session_id"] if refs else None,extra={"actor":getattr(a,"actor",None),"artifacts":refs})
    # stderr, so a successful post stays silent on stdout. Not an ack: a post
    # proves the model is active, not that it saw what some watcher printed.
    s=mb.active()
    if s and s["session_id"] and snapshot_on(s) and s.get("owner")==a.role:
        if a.kind=="REVIEW_REQUEST":
            rv=s.get("review") or {}
            bad=snapshot_problems(s,rv.get("trees") or {})
            if bad: print(f"REVIEW_SNAPSHOT_UNSUPPORTED paths={','.join(bad)} (a close will refuse until they are regular files, links or gone)",file=sys.stderr)
            st=unresolved_steers(mb,s,a.role)
            if st: print(f"UNRESOLVED_STEER {','.join(st)} (name each in a post: --reply-to it, or its id in the body)",file=sys.stderr)
        elif s.get("review"): print(review_pending_line(s),file=sys.stderr)
    if s and s["session_id"]:
        if schema(s)==1:
            r=unacked_range(mb,s,a.role)
            if r: print(f"UNACKED peer #{r[0]}..#{r[1]} (post --ack-through N or `ack --through N` once read)",file=sys.stderr)
        else:
            u=unacked_v2(mb,s,a.role)
            if u: print("UNACKED "+",".join(f"{snd}:{x}..{snd}:{y}" for snd,x,y in u)
                        +" (post --ack-through sender:N[,sender:N] or `ack --through ...` once read)",file=sys.stderr)
    return 0

def ack(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock): out=apply_ack(mb,require(mb,a.role,allow_paused=True),a.role,a.through)
    print(out); return 0

def abandon(a):
    mb=MB(root(a.repo))
    with Lock(mb.lock):
        s=require(mb,a.role,allow_paused=True); s["status"]="abandoned"; s["waiting"]=None
        s["abandon_reason"]=getattr(a,"reason",None); s["abandoned_at"]=now(); s["updated_at"]=now(); mb.save(s)
    print(f"ABANDONED session={s['session_id']}"+(f" reason={s['abandon_reason']}" if s["abandon_reason"] else "")); return 0

def named_or_active(mb,sid):
    """The session `--session` names, or the active one; refused when neither
    can be read (L-8)."""
    if sid:
        base=mb.base/"sessions"
        known={d.name for d in base.iterdir()} if base.is_dir() else set()
        if sid not in known: raise SystemExit(f"unknown session {sid!r}")
        sf=session_file(base/sid); s=readj(sf)
        if not s: raise SystemExit(f"unknown session {sid!r}")
        return check_session(s,f"session {sid}",2 if sf.name==SESSION_V2 else 1)
    s=mb.active()
    if not s: raise SystemExit("NO_ACTIVE_SESSION")
    return s

def replay(a):
    """K-4: what each participant wrote, with every break in the record stream
    marked where it is. Read-only: it writes nothing, acknowledges nothing and
    re-runs nothing."""
    mb=MB(root(a.repo)); s=named_or_active(mb,getattr(a,"session",None))
    roles=journal_roles(s)
    if a.only:
        if a.only not in roles: raise SystemExit(f"role not in session (participants: {', '.join(roles)})")
        roles=[a.only]
    for r in roles:
        p=mb.journal(s,r); last=None
        if p.exists():
            lines=journal_lines(p)
            ended=bool(lines) and lines[-1]==""
            if ended: lines=lines[:-1]
            seen=set(); prev=None
            for n,line in enumerate(lines,1):
                m=_record(line)
                if m is None:
                    # A torn tail is the one invalid line a crash leaves; it is
                    # named as that instead of as an ordinary invalid line.
                    print(f"TORN_TAIL {r}" if n==len(lines) and not ended else f"INVALID {r} line={n}")
                    continue
                seq=m.get("seq")
                if not good_seq(seq):
                    # Damage replay exists to show, never a reason to fail.
                    print(f"BAD_SEQ {r} line={n}")
                    continue
                if seq in seen: print(f"DUPLICATE {r} seq={seq}")
                elif prev is not None and seq!=prev+1:
                    print(f"GAP {r} after={prev} next={seq}")
                seen.add(seq); prev=seq
                body=str(m.get("body","")).split("\n",1)[0]
                print(f"{r}#{seq} {m.get('at','')} {m.get('kind','')} {body}")
                last=m
        latest=readj(mb.latest(s,r))
        j=last["seq"] if last else 0
        if latest is None:
            if last: print(f"MISSING_LATEST {r} journal={j}")
        elif not isinstance(latest,dict) or not good_seq(latest.get("seq")):
            print(f"LATEST_INVALID {r}")
        else:
            got=latest.get("seq",0)
            if got<j: print(f"LATEST_BEHIND {r} latest={got} journal={j}")
            elif got>j: print(f"LATEST_AHEAD {r} latest={got} journal={j}")
            elif latest!=last: print(f"LATEST_MISMATCH {r} seq={got}")
    print("EVENTS")
    for e in s.get("events") or []:
        extra=(f" actor={e['actor']}" if e.get("actor") else "")+(f" offer={e['handoff']['offer_id']}" if (e.get("handoff") or {}).get("offer_id") else "")
        print(f"EVENT {e.get('at','')} {e.get('event','')} {e.get('role','')}{extra}")
    return 0

def good_seq(v):
    """A usable `seq`: a positive integer (a JSON `true` is not one)."""
    return isinstance(v,int) and not isinstance(v,bool) and v>0

def never_opened(d,rec):
    """S-7: whether `rec`, the record of session directory `d`, is what an
    opening that died before its pointer leaves: a valid active record, and
    nothing in the areas `start` fills after the pointer. A record or an area
    that is missing or unreadable is not."""
    try:
        if not isinstance(rec,dict) or rec.get("session_id")!=d.name or check_session(rec,f"session {d.name}",2)["status"]!="active": return False
        return not any(any((d/area).iterdir()) for area in ("journal","latest","health","cursor"))
    except (SystemExit,OSError): return False

def orphan_reason(d,live):
    """Why session directory `d` is an orphan (K-5), or None. A record that
    cannot be read is refused, never judged (L-8)."""
    if d.name==live: return None
    sf=session_file(d)
    try: raw=sf.read_text(encoding="utf-8")
    except FileNotFoundError: return "no-record"
    except (OSError,UnicodeDecodeError) as e:
        raise SystemExit(f"session directory {d.name!r} has an unreadable {sf.name} ({type(e).__name__}); refusing to judge it")
    try: s=json.loads(raw)
    except json.JSONDecodeError:
        raise SystemExit(f"session directory {d.name!r} has an unreadable {sf.name}; refusing to judge it")
    if not isinstance(s,dict) or s.get("session_id")!=d.name:
        raise SystemExit(f"session directory {d.name!r} does not hold its own session record; refusing to judge it")
    # A record this build cannot operate is refused before it is judged (V-3),
    # so a newer build's session is never read as abandoned work.
    check_session(s,f"session {d.name}",2 if sf.name==SESSION_V2 else 1)
    st=s.get("status")
    if st not in ("active","paused","parked","completed","abandoned"):
        raise SystemExit(f"session directory {d.name!r} has an unknown status {st!r}; refusing to judge it")
    if st in TERMINAL or st=="parked": return None
    return "unreferenced"

def orphan_scan(mb):
    """Every orphan, by directory name. Links are never followed or judged."""
    base=mb.base/"sessions"
    if reparse(base) or not base.is_dir(): return {}
    p=mb.pointer(); live=p.get("session_id") if p else None
    out={}
    for d in sorted(base.iterdir()):
        if reparse(d) or not d.is_dir(): continue
        why=orphan_reason(d,live)
        if why: out[d.name]=why
    return out

def orphans(a):
    """K-5: list the session directories no protocol path can reach, or remove
    one of them after checking it again under the state lock."""
    mb=MB(root(a.repo))
    if not a.remove:
        for sid,why in orphan_scan(mb).items(): print(f"ORPHAN {sid} reason={why}")
        return 0
    sid=a.remove
    with Lock(mb.lock):
        # The same lock `start` holds across its record, pointer, health and
        # cursor writes: nothing half-started is ever seen here.
        d=mb.base/"sessions"/sid
        ok=re.fullmatch(r"[0-9A-Za-z-]+",sid) and not reparse(mb.base/"sessions") and not reparse(d) and d.is_dir()
        p=mb.pointer() if ok else None
        if not ok or not orphan_reason(d,p.get("session_id") if p else None):
            raise SystemExit(f"NOT_AN_ORPHAN {sid}")
        # The whole tree is checked before anything goes, as `purge` does: a
        # link found part-way through must not leave half an orphan deleted.
        check_deletable(d)
        # The sentinel of an opening that died names this record (S-7). It goes
        # first: left behind, it would name a session nobody can read.
        mb.unpoint({"session_id":sid})
        rmtree_no_links(d)
    print(f"REMOVED {sid}")
    return 0

def transcript(a):
    mb=MB(root(a.repo))
    s=named_or_active(mb,getattr(a,"session",None))
    arr=[]
    for r in journal_roles(s):
        p=mb.journal(s,r)
        if p.exists():
            arr.extend(journal_records(p))
    if len(participants(s))>2:
        for u in (s.get("units") or []):
            if u.get("authority"): print(authority_line(u.get("owner"),u["authority"],unit_label(u.get("work_unit"),u.get("unit_id"))))
        print(authority_line(s["owner"],authority(s),unit_label(s.get("work_unit"),s.get("unit_id"))))
        print()
    # Every message carries the work unit it was written under. Dropping it here
    # made a multi-unit transcript unattributable - the one place the history is
    # meant to be readable back.
    for m in sorted(arr,key=lambda x:(x.get("at",""),x.get("role",""),x.get("seq",0))):
        unit=f" [{unit_label(m.get('work_unit'),m.get('unit_id'))}]" if m.get("work_unit") else ""
        mk=route_marks(m) if m.get("msg_id") else ""
        print(f"## {m['at']} {m['role']} #{m['seq']} {m['kind']}{unit}{mk}\n{m.get('body','')}{art_lines(m)}\n")
    # The closing record, after the mail it closed, for the same reason `park`
    # keeps its reason: a transcript read later must say why the work stopped.
    if s.get("status")=="abandoned" and s.get("abandon_reason"):
        print(f"## {s.get('abandoned_at') or s.get('updated_at')} ABANDONED\n{s['abandon_reason']}\n")
    return 0

def parser():
    p=argparse.ArgumentParser(); p.add_argument("--repo"); sp=p.add_subparsers(dest="cmd",required=True)
    def rc(n): q=sp.add_parser(n); q.add_argument("--role",type=participant,required=True); return q
    q=rc("start"); q.add_argument("--task",dest="body"); q.add_argument("--task-file",dest="body_file"); q.add_argument("--work-unit")
    q.add_argument("--with",dest="with_",help="the other participant(s), comma-separated; default: the historic claude/codex partner")
    q.add_argument("--advisers",help="non-owner participant(s) who advise but need not agree; default: none, so every non-owner is a required reviewer")
    # Only `start` takes it. The mode is a property of the mailbox from then on,
    # so the navigator's `join` and every later command read it rather than being
    # told again — and cannot be told a different one.
    q.add_argument("--no-vcs",action="store_true",help="anchor ownership to a content digest of this directory instead of Git HEAD; refused inside a Git working tree")
    q.add_argument("--context-summaries",action="store_true",help="opt into advisory LocalMind session summaries")
    q.add_argument("--signoff",choices=SIGNOFFS,default="strict",
                   help="how complete and next-unit read a VERDICT, frozen for the session: strict (default) counts the tokens of its "
                        "first line (spec M-6a); legacy accepts any first line starting `AGREE ` and keeps the claude/codex pair on "
                        "schema 1, for a peer on an older build")
    q.add_argument("--review-snapshot",action="store_true",
                   help="close a unit only on the exact bytes its reviewers saw; every participant must run a build with this feature. "
                        "The default for a strict session whose participants are all Claude Code, Codex or Antigravity CLI")
    q.add_argument("--no-review-snapshot",action="store_true",help="start without review snapshots where they would be the default")
    q.add_argument("--wake",choices=("native",),help="also wake each recipient through its own host (codex queue); the mailbox wake stays")
    q.add_argument("--host-name",help="native wake, Claude participant: this session's own name as its host reports it (unambiguous there)")
    q.add_argument("--allow-waiter-off",action="store_true",help="native wake: let a participant run with no waiter once every incoming direction is proven (a Required feature)")
    q.add_argument("--standby",help="the participant(s), comma-separated in participant order, that stand by for the one reviewer seat: they get no mail, and the seat moves to the first healthy one by quota (a Required feature)")
    q.set_defaults(fn=start)
    q=rc("rebind"); q.add_argument("--host-name",help="Claude participant: the session's name exactly as its host reports it now")
    q.add_argument("--wake-inputs",help="native wake: this host's own settings, k=v,... (host notes, Native wake)")
    q.set_defaults(fn=rebind)
    q=rc("unbind"); q.add_argument("--reason"); q.set_defaults(fn=unbind)
    q=rc("wake-proof"); q.add_argument("--msg-id",required=True); q.add_argument("--attest",required=True,help="no-waiter,turn-ended,hint-started-turn")
    q.set_defaults(fn=wake_proof)
    q=rc("join"); q.add_argument("--timeout",type=int,default=0); q.add_argument("--poll",type=float,default=1)
    q.add_argument("--wake-inputs",help="native wake: this host's own settings, k=v,... (host notes, Native wake)")
    q.add_argument("--waiter",choices=("keep","off"),help="native wake: keep this role's waiter, or run without one once every incoming direction is proven")
    q.add_argument("--host-name",help="native wake, Claude participant: this session's own name as its host reports it (unambiguous there)")
    q.set_defaults(fn=join)
    q=rc("post"); q.add_argument("--kind",choices=sorted(KINDS),required=True); q.add_argument("--body"); q.add_argument("--body-file"); q.add_argument("--expect-reply",action="store_true")
    q.add_argument("--ack-through",help="acknowledge peer mail through N, or sender:N[,sender:N] with three participants")
    q.add_argument("--to",help="recipient(s), comma-separated; required with three participants unless replying")
    q.add_argument("--reply-to",help="the msg_id (<role>:<seq>) this answers; the reply goes to its author")
    q.add_argument("--broadcast",action="store_true",help="send to every participant (ESCALATE only)")
    q.add_argument("--forward",action="store_true",help="pass the --reply-to message on to --to; spends one forward edge")
    q.add_argument("--actor",choices=sorted(ACTORS),help="claim who acted (self-asserted; never identity or authority)")
    q.add_argument("--artifact",action="append",metavar="ID",help="attach a stored artifact by id (repeatable)")
    q.set_defaults(fn=cmd_post)
    for n,b in (("watch",True),("peek",False)):
        q=rc(n); q.add_argument("--timeout",type=int,default=0); q.add_argument("--poll",type=float,default=1); q.add_argument("--stale-after",type=int,default=900)
        q.add_argument("--ack-through",help="acknowledge through N, or sender:N[,sender:N], before waiting"); q.set_defaults(fn=lambda a,x=b:watch(a,x))
    q=rc("ack"); q.add_argument("--through",required=True,help="N, or sender:N[,sender:N]"); q.set_defaults(fn=ack)
    q=rc("health"); q.add_argument("--status",choices=sorted(HEALTH),required=True); q.add_argument("--reason"); q.add_argument("--resume-at"); q.set_defaults(fn=health)
    q=sp.add_parser("status"); q.set_defaults(fn=status)
    q=sp.add_parser("brief"); q.add_argument("--role",required=True,type=participant); q.set_defaults(fn=brief)
    q=sp.add_parser("usage"); q.add_argument("--role",type=participant); q.add_argument("--report-id"); q.add_argument("--session")
    for f in ("input-tokens","output-tokens","cache-creation-input-tokens","cache-read-input-tokens"):
        q.add_argument("--"+f,type=int,default=0)
    q.add_argument("--cost-microusd",type=int); q.add_argument("--limit-percent",type=int)
    q.add_argument("--activity",choices=("waiting","work"))
    q.add_argument("--expect-session"); q.add_argument("--expect-unit"); q.set_defaults(fn=usage)
    q=rc("takeover-authorize"); q.add_argument("--to",required=True); q.add_argument("--duty",choices=("owner","reviewer"),required=True); q.add_argument("--revoke",action="store_true"); q.set_defaults(fn=takeover_authorize)
    q=rc("takeover"); q.add_argument("--from",dest="from_role",required=True); q.add_argument("--duty",choices=("owner","reviewer"),required=True); q.set_defaults(fn=takeover)
    q=rc("summary"); q.set_defaults(fn=summary)
    q=rc("reviewer-transfer"); q.add_argument("--to",required=True); q.set_defaults(fn=reviewer_transfer)
    q=rc("quota-observe"); q.add_argument("--used-percent",type=float,help="the provider's highest used percentage over its quota windows; optional only with --usage-allowed no")
    q.add_argument("--resume-at",help="when the windows at or above the limit reset (UTC)"); q.add_argument("--expect-session"); q.add_argument("--expect-epoch",type=int)
    q.add_argument("--usage-allowed",choices=("yes","no","unknown"),default="unknown",help="the provider's own word on whether the account may be used"); q.set_defaults(fn=quota_observe)
    q=rc("override-pause"); q.add_argument("--actor",choices=sorted(ACTORS),required=True); q.add_argument("--reason",required=True); q.set_defaults(fn=override_pause)
    for n,f,h in (("add-standby",add_standby,"the seat account to add as the last standby"),
                  ("remove-standby",remove_standby,"the standby to remove; never the seat holder")):
        q=rc(n); q.add_argument("--standby",type=participant,required=True,help=h)
        q.add_argument("--actor",choices=sorted(ACTORS),required=True,help="the user asked for this change (T-8)"); q.set_defaults(fn=f)
    q=rc("guard-write"); q.add_argument("--path"); q.set_defaults(fn=guard)
    q.add_argument("--ack-through",help="acknowledge peer mail through N, or sender:N[,sender:N], before the check")
    q=rc("endpoint"); g=q.add_mutually_exclusive_group(required=True); g.add_argument("--register",action="store_true"); g.add_argument("--unregister",action="store_true")
    q.add_argument("--transport"); q.add_argument("--address"); q.add_argument("--ttl",type=int,help="seconds until the registration expires"); q.set_defaults(fn=endpoint)
    q=rc("accept"); q.add_argument("--msg-id",required=True); q.add_argument("--generation",type=int,required=True); q.set_defaults(fn=accept)
    q=rc("record-push"); q.add_argument("--msg-id",required=True); q.add_argument("--to",required=True); q.add_argument("--generation",type=int,required=True)
    q.add_argument("--outcome",choices=["sent","refused","failed","timeout"],required=True); q.set_defaults(fn=record_push)
    q=rc("handoff-offer"); q.add_argument("--to",help="the incoming owner; required with three participants"); q.set_defaults(fn=handoff_offer)
    q=rc("handoff-accept"); q.add_argument("--actor",choices=sorted(ACTORS)); q.set_defaults(fn=handoff_accept)
    q=rc("handoff-decline"); q.add_argument("--actor",choices=sorted(ACTORS)); q.set_defaults(fn=handoff_decline)
    q=rc("handoff-withdraw"); q.add_argument("--actor",choices=sorted(ACTORS)); q.set_defaults(fn=handoff_withdraw)
    q=rc("phase"); q.add_argument("--phase",choices=("huddle","implement","review","blocked","complete"),required=True); q.set_defaults(fn=phase)
    q=rc("verify-request"); q.add_argument("--criteria"); q.add_argument("--criteria-file"); q.add_argument("--check",action="append"); q.add_argument("--file",action="append"); q.add_argument("--round",default="1")
    q.add_argument("--pack",action="store_true",help="also store an immutable review pack and name it in the request")
    q.add_argument("--tests",help="with --pack: run this command and record its exit code and last lines")
    q.set_defaults(fn=verify_request)
    q=rc("next-unit"); q.add_argument("--task",dest="body"); q.add_argument("--task-file",dest="body_file"); q.add_argument("--work-unit")
    q.add_argument("--brief",action="store_true")
    q.add_argument("--advisers",help="advisers for the new unit, or 'none'; default: the current unit's advisers")
    q.set_defaults(fn=next_unit)
    q=rc("complete"); q.set_defaults(fn=complete)
    q=rc("review-withdraw"); q.add_argument("--reason"); q.set_defaults(fn=review_withdraw)
    q=rc("abandon"); q.add_argument("--reason"); q.set_defaults(fn=abandon)
    q=rc("purge"); g=q.add_mutually_exclusive_group(); g.add_argument("--session"); g.add_argument("--all-closed",action="store_true"); q.add_argument("--apply",action="store_true"); q.set_defaults(fn=purge)
    q=rc("park"); q.add_argument("--reason"); q.add_argument("--actor",choices=sorted(ACTORS)); q.set_defaults(fn=park)
    q=rc("resume"); q.add_argument("--session"); q.add_argument("--actor",choices=sorted(ACTORS)); q.set_defaults(fn=resume)
    q=sp.add_parser("transcript"); q.add_argument("--session"); q.set_defaults(fn=transcript)
    q=sp.add_parser("replay"); q.add_argument("--session"); q.add_argument("--only",type=participant,metavar="ROLE"); q.set_defaults(fn=replay)
    q=sp.add_parser("orphans"); q.add_argument("--remove",metavar="SESSION"); q.set_defaults(fn=orphans)
    q=sp.add_parser("artifact"); asp=q.add_subparsers(dest="artifact_op",required=True)
    r=asp.add_parser("put"); r.add_argument("--role",type=participant,required=True); r.add_argument("--type",required=True)
    r.add_argument("--meta"); r.add_argument("paths",nargs="+"); r.set_defaults(fn=artifact_put)
    r=asp.add_parser("list"); r.add_argument("--session"); r.set_defaults(fn=artifact_list)
    r=asp.add_parser("show"); r.add_argument("id"); r.add_argument("--session"); r.set_defaults(fn=artifact_show)
    r=asp.add_parser("get"); r.add_argument("id"); r.add_argument("--out",required=True); r.add_argument("--session"); r.set_defaults(fn=artifact_get)
    return p
def select_anchor(a):
    """Pick where this command runs: `--repo`, then `PAIR_REPO`, then the cwd.

    A stale `PAIR_REPO` fails here, loudly, and never falls back to the cwd:
    silently running against a different tree than the one named is worse than
    stopping. Only `start` may name a directory with no mailbox yet."""
    if a.repo: a.anchor_source="flag"; return
    env=os.environ.get("PAIR_REPO")
    if not env: a.anchor_source="cwd"; return
    a.anchor_source="env"; q=Path(env).expanduser()
    if not q.is_dir(): raise SystemExit(f"PAIR_REPO={env} is not a directory; fix or unset it (no fallback to the current directory)")
    if a.cmd!="start" and find_mailbox(q.resolve()) is None:
        raise SystemExit(f"PAIR_REPO={env} has no pair mailbox; fix or unset it (no fallback to the current directory)")
    a.repo=str(q)

def anchor_line(a):
    return f"ANCHOR={root(a.repo)} source={getattr(a,'anchor_source','flag')}"

if __name__=="__main__":
    a=parser().parse_args()
    try:
        try:
            select_anchor(a)
            try: rc=a.fn(a) or 0
            finally: push_all()
            raise SystemExit(rc)
        except json.JSONDecodeError as e:
            # A record that exists but cannot be read is refused, never read as
            # absent (spec L-8).
            raise SystemExit(f"corrupt mailbox: {e.msg}; refusing to continue") from None
    except SystemExit as e:
        # Every error names the tree it ran against, so a stale anchor is
        # visible at the moment it causes a failure rather than one step later.
        if isinstance(e.code,str) and "PAIR_REPO=" not in e.code:
            raise SystemExit(f"{e.code} [anchor={a.repo or os.getcwd()} source={getattr(a,'anchor_source','cwd')}]")
        raise
