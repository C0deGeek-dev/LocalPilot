//! Posting: addressing (spec A-1..A-6), the append (M-1, M-2, J-1) and the
//! session update that follows it (W-1, W-2).

use serde_json::{json, Value};

use super::read::num_at;
use super::seat::{
    recipients, seat_pool, session_protocol, standby_on, standbys, superseded, NO_MAIL,
};
use super::{
    clear_pause, num, participants, pauses, refused, review_epoch, schema, seq_of, sid, str_of,
    strings, the_peer, waiting_map, Mesh, Obj, Out, BROADCAST_KINDS, FORWARD_TTL, KINDS, MAX_BODY,
};
use crate::error::MeshError;
use crate::jsonl;
use crate::lock::Lock;
use crate::timefmt::utc_now;

use super::review;

/// What `post` was asked to send.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PostArgs {
    pub kind: String,
    pub body: String,
    pub expect_reply: bool,
    /// Comma-separated recipients, as given.
    pub to: Option<String>,
    pub reply_to: Option<String>,
    pub broadcast: bool,
    pub forward: bool,
    /// `N` or `sender:N[,sender:N]`, acknowledged before the post.
    pub ack_through: Option<String>,
    /// Post only while this is still the session's `ownership_epoch`: a seat
    /// notice belongs to the transition that left that epoch (spec T-6).
    pub seat_epoch: Option<i64>,
    /// Optional record keys (spec M-8, U-6): each is written only when it is
    /// not null, so an older reader sees nothing it must understand.
    pub extra: Obj,
}

/// What a guarded post requires of the session. It is checked on the same
/// read of the session record the message is stamped from, so the post
/// either lands in exactly the unit it was planned for or not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expect {
    pub session_id: String,
    pub unit_id: Option<String>,
    /// The poster must be a required reviewer and not the owner.
    pub reviewer: bool,
    /// The poster must own the unit, with no handoff pending.
    pub owner: bool,
}

impl Expect {
    fn check(&self, s: &Obj, role: &str) -> Result<(), MeshError> {
        if sid(s) != self.session_id {
            return Err(refused(format!("STALE session is now {}", sid(s))));
        }
        if str_of(s, "unit_id") != self.unit_id.as_deref() {
            return Err(refused("STALE the work unit changed"));
        }
        if self.owner {
            let handoff = s.get("handoff").is_some_and(|h| !h.is_null());
            if str_of(s, "owner") != Some(role) || handoff {
                return Err(refused("STALE no longer the owner"));
            }
        }
        if self.reviewer {
            let (owner, required, _) = super::authority(s);
            if owner == role || !required.iter().any(|r| r == role) {
                return Err(refused("STALE no longer a required reviewer"));
            }
        }
        Ok(())
    }
}

/// The directed-mail fields a schema-2 message carries.
struct Route {
    to: Vec<String>,
    broadcast: bool,
    reply_to: Option<String>,
    thread_id: Option<String>,
    route_trace: Vec<String>,
    ttl: Value,
    forward: bool,
}

fn check_recipients(s: &Obj, role: &str, named: &[String]) -> Result<(), MeshError> {
    let parts = participants(s);
    let sb = standbys(s);
    for x in named {
        if !parts.contains(x) {
            return Err(refused(format!(
                "unknown recipient {x:?} (participants: {})",
                parts.join(", ")
            )));
        }
        if x == role {
            return Err(refused("a participant cannot address itself"));
        }
        if sb.contains(x) {
            return Err(refused(format!(
                "{NO_MAIL} {x} is on standby: it receives no mail until it holds the reviewer seat"
            )));
        }
    }
    let mut seen = named.to_vec();
    seen.sort();
    seen.dedup();
    if seen.len() != named.len() {
        return Err(refused("--to names a recipient twice"));
    }
    Ok(())
}

/// A failure after a post's durable append, as POSTED_INCOMPLETE (spec M-7).
/// A lock that stayed held is named without the retryable "busy" wording.
fn incomplete(m: &Obj, role: &str, what: &str, e: &MeshError) -> MeshError {
    let msg_id = str_of(m, "msg_id").map_or_else(
        || {
            format!(
                "{role}:{}",
                m.get("seq").and_then(Value::as_i64).unwrap_or(0)
            )
        },
        str::to_owned,
    );
    let cause = match e {
        MeshError::LockBusy(_) => "the state lock stayed held".to_owned(),
        MeshError::Io { .. } => format!("{what} (io error)"),
        MeshError::Refused(_) => format!("{what} (refused)"),
        _ => format!("{what} (error)"),
    };
    MeshError::PostedIncomplete { msg_id, cause }
}

impl Mesh {
    /// Recipients and lineage for a post, validated on snapshot `s`. Schema 1
    /// is the historic pair: its peer is implicit and directed-mail flags are
    /// refused rather than ignored.
    fn address(
        &self,
        s: &Obj,
        role: &str,
        a: &PostArgs,
        internal: bool,
    ) -> Result<Option<Route>, MeshError> {
        let kind = a.kind.as_str();
        if schema(s) == 1 {
            if a.to.is_some() || a.reply_to.is_some() || a.broadcast || a.forward {
                return Err(refused(
                    "--to, --reply-to and --broadcast need an N-party session (start it with --with)",
                ));
            }
            the_peer(s, role)?;
            return Ok(None);
        }
        let reply_to = a.reply_to.clone();
        if a.broadcast && a.forward {
            return Err(refused(
                "--forward and --broadcast are exclusive: a forward goes to named recipients",
            ));
        }
        if a.broadcast {
            if reply_to.is_some() {
                return Err(refused("--broadcast and --reply-to are exclusive; a threaded ESCALATE goes to the thread origin"));
            }
            if !internal && !BROADCAST_KINDS.contains(&kind) {
                return Err(refused(format!(
                    "--broadcast is allowed only for {}; {kind} notices come from their own commands",
                    BROADCAST_KINDS.join(", ")
                )));
            }
            if a.expect_reply {
                return Err(refused(
                    "--broadcast cannot --expect-reply: a notice must not create a wait",
                ));
            }
            if a.to.is_some() {
                return Err(refused("--broadcast and --to are exclusive"));
            }
            return Ok(Some(Route {
                to: recipients(s, role),
                broadcast: true,
                reply_to: None,
                thread_id: None,
                route_trace: vec![role.to_owned()],
                ttl: Value::Null,
                forward: false,
            }));
        }
        let mut named: Vec<String> =
            a.to.as_deref()
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_owned)
                .collect();
        let not_visible = |r: &str| {
            refused(format!(
                "--reply-to {r}: no such message visible to {role} in this session"
            ))
        };
        if a.forward {
            let Some(r) = reply_to else {
                return Err(refused(
                    "--forward needs --reply-to <msg_id> (the message being forwarded)",
                ));
            };
            if named.is_empty() {
                return Err(refused(
                    "--forward needs --to (who the request goes to next)",
                ));
            }
            let mref = self
                .find_visible(s, &r, role)?
                .ok_or_else(|| not_visible(&r))?;
            check_recipients(s, role, &named)?;
            let author = str_of(&mref, "role").unwrap_or_default().to_owned();
            let mut route = strings(mref.get("route_trace"));
            if route.is_empty() {
                route = vec![author];
            }
            if route.iter().any(|x| x == role) {
                return Err(refused(format!(
                    "{role} is already on this request's route ({}); forward only a request you received. Reply instead, or ESCALATE to the thread origin",
                    route.join(" -> ")
                )));
            }
            route.push(role.to_owned());
            let ttl = match mref.get("ttl") {
                None | Some(Value::Null) => FORWARD_TTL,
                Some(v) => num(v),
            };
            if ttl <= 0 {
                return Err(refused(format!(
                    "{r} may not be forwarded again (ttl exhausted); reply to it, or ESCALATE to the thread origin"
                )));
            }
            let looped: Vec<&str> = named
                .iter()
                .filter(|x| route.contains(x))
                .map(String::as_str)
                .collect();
            if !looped.is_empty() {
                return Err(refused(format!(
                    "{} already on this request's route ({}); a forward cannot loop. Reply instead, or ESCALATE to the thread origin",
                    looped.join(", "),
                    route.join(" -> ")
                )));
            }
            let thread = str_of(&mref, "thread_id").map_or_else(|| r.clone(), str::to_owned);
            return Ok(Some(Route {
                to: named,
                broadcast: false,
                reply_to: Some(r),
                thread_id: Some(thread),
                route_trace: route,
                ttl: json!(ttl - 1),
                forward: true,
            }));
        }
        check_recipients(s, role, &named)?;
        if let Some(r) = reply_to {
            let mref = self
                .find_visible(s, &r, role)?
                .ok_or_else(|| not_visible(&r))?;
            let author = str_of(&mref, "role").unwrap_or_default().to_owned();
            let thread = str_of(&mref, "thread_id").map_or_else(|| r.clone(), str::to_owned);
            if kind == "ESCALATE" && named.is_empty() {
                let origin = thread.split(':').next().unwrap_or_default().to_owned();
                named = vec![if origin == role {
                    author.clone()
                } else {
                    origin
                }];
            }
            if named.is_empty() {
                named = vec![author.clone()];
            }
            if kind != "ESCALATE" && named != [author.clone()] {
                return Err(refused(format!(
                    "a reply goes to the author of {r} ({author}); reaching anyone else is a forward"
                )));
            }
            if author == role && kind != "ESCALATE" {
                return Err(refused("a reply to your own message has no recipient"));
            }
            check_recipients(s, role, &named)?;
            let mut trace = strings(mref.get("route_trace"));
            if trace.is_empty() {
                trace = vec![author];
            }
            return Ok(Some(Route {
                to: named,
                broadcast: false,
                reply_to: Some(r),
                thread_id: Some(thread),
                route_trace: trace,
                ttl: mref.get("ttl").cloned().unwrap_or(Value::Null),
                forward: false,
            }));
        }
        if named.is_empty() {
            let o = recipients(s, role);
            if o.len() != 1 {
                return Err(refused(format!(
                    "--to is required with {} participants",
                    participants(s).len()
                )));
            }
            named = o;
        }
        check_recipients(s, role, &named)?;
        Ok(Some(Route {
            to: named,
            broadcast: false,
            reply_to: None,
            thread_id: None,
            route_trace: vec![role.to_owned()],
            ttl: Value::Null,
            forward: false,
        }))
    }

    /// Append one message to `role`'s journal and update the session.
    ///
    /// `expect_sid` pins the post to the session a caller already resolved;
    /// `internal` lets a command's own notice (a HELLO) be broadcast.
    pub(crate) fn post_message(
        &self,
        role: &str,
        a: &PostArgs,
        expect_sid: Option<&str>,
        internal: bool,
        guard: Option<&Expect>,
    ) -> Result<Obj, MeshError> {
        let s = self.require(role, true)?;
        self.check_artifact_refs(role, &a.extra)?;
        if let Some(g) = guard {
            g.check(&s, role)?;
        }
        if let Some(want) = expect_sid {
            if sid(&s) != want {
                return Err(refused(format!(
                    "session changed under this command (expected {want}, active {})",
                    sid(&s)
                )));
            }
        }
        if let Some(epoch) = a.seat_epoch.filter(|e| *e != num_at(&s, "ownership_epoch")) {
            return Err(superseded(epoch));
        }
        let kind = a.kind.as_str();
        if !KINDS.contains(&kind) {
            return Err(refused("invalid kind"));
        }
        // A guarded post was planned on an earlier read: a recipient that went on
        // standby since then makes it stale, not wrong.
        let route = self
            .address(&s, role, a, internal)
            .map_err(|e| match (e, guard) {
                (MeshError::Refused(why), Some(_)) if why.starts_with(NO_MAIL) => {
                    refused(format!("STALE {why}"))
                }
                (e, _) => e,
            })?;
        let body = a.body.trim();
        if body.is_empty() {
            return Err(refused("refusing to post an empty message; a body that failed to render is worse than no post, because the peer treats it as a real turn"));
        }
        if a.body.chars().count() > MAX_BODY {
            return Err(refused(
                "message too large; reference a repo artifact instead",
            ));
        }
        // The owner's review request carries the bytes it asks about: the
        // snapshot is taken before the append and published only after it
        // (spec RS-2).
        let trees = if kind == "REVIEW_REQUEST"
            && review::snapshot_on(&s)
            && str_of(&s, "owner") == Some(role)
        {
            Some(self.review_snapshot(&s)?)
        } else {
            None
        };
        // A post is proof of life: it clears the poster's own recorded pause,
        // provided nobody replaced that pause since this command read it. A seat
        // account's pause clears only by its join or its own quota reading: its
        // seat notices are posted while it is paused (spec T-6).
        let entry_pause = pauses(&s)
            .get(role)
            .filter(|_| !seat_pool(&s).iter().any(|r| r == role))
            .cloned();
        if let Some(ep) = &entry_pause {
            let _g = self.state_lock()?;
            if let Some(mut fresh) = self.active()? {
                if sid(&fresh) == sid(&s) && pauses(&fresh).get(role) == Some(ep) {
                    clear_pause(&mut fresh, role);
                    fresh.insert("updated_at".into(), json!(utc_now()));
                    self.save(&fresh)?;
                    self.set_health(&fresh, role, "ready", None, None)?;
                }
            }
        }
        let jp = self.mb.journal(sid(&s), role);
        let m = {
            let _g = Lock::acquire(&self.mb.role_lock(sid(&s), role))?;
            // A seat notice is posted once however often it is offered (T-6).
            if let Some(epoch) = a.seat_epoch {
                let posted = jsonl::records(&jp)?.into_iter().find(|old| {
                    str_of(old, "kind") == Some(kind)
                        && old.get("epoch").and_then(Value::as_i64) == Some(epoch)
                        && str_of(old, "body") == Some(body)
                });
                if let Some(old) = posted {
                    return Ok(old);
                }
            }
            let seq = self.journal_head(&s, role)? + 1;
            let at = utc_now();
            let mut m = Obj::new();
            m.insert("seq".into(), json!(seq));
            m.insert("at".into(), json!(at));
            m.insert("role".into(), json!(role));
            m.insert("kind".into(), json!(kind));
            m.insert(
                "work_unit".into(),
                s.get("work_unit").cloned().unwrap_or(Value::Null),
            );
            m.insert(
                "unit_id".into(),
                s.get("unit_id").cloned().unwrap_or(Value::Null),
            );
            m.insert("expect_reply".into(), json!(a.expect_reply));
            m.insert("body".into(), json!(body));
            if schema(&s) == 2 {
                m.insert(
                    "owner".into(),
                    s.get("owner").cloned().unwrap_or(Value::Null),
                );
            }
            // The review epoch of the same reading (see `Mesh::invalidate`).
            if schema(&s) == 2 && kind == "VERDICT" {
                m.insert("review_epoch".into(), json!(review_epoch(&s)));
            }
            // The seat epoch it was addressed under, for the seat gate (T-6).
            if standby_on(&s) {
                m.insert("epoch".into(), json!(num_at(&s, "ownership_epoch")));
            }
            if seq == 1 {
                m.insert("protocol".into(), json!(session_protocol(&s)));
            }
            if let Some(r) = &route {
                let mid = format!("{role}:{seq}");
                m.insert("msg_id".into(), json!(mid));
                m.insert("to".into(), json!(r.to));
                m.insert("reply_to".into(), json!(r.reply_to));
                m.insert("broadcast".into(), json!(r.broadcast));
                m.insert(
                    "thread_id".into(),
                    json!(r.thread_id.clone().unwrap_or(mid)),
                );
                m.insert("route_trace".into(), json!(r.route_trace));
                m.insert("ttl".into(), r.ttl.clone());
                m.insert("forward".into(), json!(r.forward));
            }
            for (k, v) in &a.extra {
                if !v.is_null() {
                    m.insert(k.clone(), v.clone());
                }
            }
            if let Some(t) = &trees {
                m.insert("review_snapshot".into(), json!(review::digest(t)));
            }
            jsonl::append(&jp, &m)?;
            // In the journal now, so owed its wakes even if a later step
            // fails (P-3). Only queued here: the caller dials once the
            // command holds no lock.
            self.queue_push(&s, &m);
            // The append is the durability point (spec M-7): from here no
            // failure may look retryable.
            crate::fsio::write_json(&self.mb.latest(sid(&s), role), &m)
                .map_err(|e| incomplete(&m, role, "the latest record could not be written", &e))?;
            m
        };
        self.after_post(
            &s,
            role,
            &m,
            entry_pause.is_some(),
            a.expect_reply,
            trees.as_ref(),
        )
        .map_err(|e| incomplete(&m, role, "the session update did not complete", &e))?;
        Ok(m)
    }

    /// The session update a post makes: recovered health, and the waits it
    /// answers or opens (spec W-1, W-2).
    fn after_post(
        &self,
        s: &Obj,
        role: &str,
        m: &Obj,
        had_pause: bool,
        expect: bool,
        trees: Option<&review::Trees>,
    ) -> Result<(), MeshError> {
        let _g = self.state_lock_after_append()?;
        let Some(mut fresh) = self.active()? else {
            return Ok(());
        };
        if sid(&fresh) != sid(s) {
            return Ok(());
        }
        if !had_pause && !pauses(&fresh).contains_key(role) {
            let h = self.health_of(&fresh, role)?;
            if matches!(
                str_of(&h, "status"),
                Some("rate_limited" | "paused" | "offline")
            ) {
                self.set_health(&fresh, role, "ready", None, None)?;
            }
        }
        // A seat move ends what a post may answer or open, as a unit boundary
        // does (spec T-6).
        let same_epoch = !m.contains_key("epoch") || m.get("epoch") == fresh.get("ownership_epoch");
        if fresh.get("unit_id") == m.get("unit_id") && same_epoch {
            let seq = seq_of(m);
            let at = m.get("at").cloned().unwrap_or(Value::Null);
            let kind = str_of(m, "kind").unwrap_or_default();
            if schema(&fresh) == 1 {
                let answered = fresh
                    .get("waiting")
                    .and_then(Value::as_object)
                    .is_some_and(|w| str_of(w, "for_role") == Some(role));
                if answered {
                    fresh.insert("waiting".into(), Value::Null);
                }
                if expect {
                    let peer = the_peer(&fresh, role)?;
                    fresh.insert(
                        "waiting".into(),
                        json!({"from_role": role, "for_role": peer, "seq": seq, "kind": kind, "since": at}),
                    );
                }
            } else {
                let mut wm = waiting_map(&fresh);
                if let Some(rt) = str_of(m, "reply_to") {
                    let fwd = m.get("forward").and_then(Value::as_bool).unwrap_or(false);
                    let mut done = false;
                    if let Some(Value::Object(e)) = wm.get_mut(rt) {
                        let pending = strings(e.get("pending"));
                        if !fwd && kind != "ESCALATE" && pending.iter().any(|x| x == role) {
                            let rest: Vec<String> =
                                pending.into_iter().filter(|x| x != role).collect();
                            let mut by = strings(e.get("answered_by"));
                            by.push(role.to_owned());
                            done = rest.is_empty();
                            e.insert("pending".into(), json!(rest));
                            e.insert("answered_by".into(), json!(by));
                        }
                    }
                    if done {
                        wm.remove(rt);
                    }
                }
                if expect {
                    let mid = str_of(m, "msg_id").unwrap_or_default().to_owned();
                    wm.insert(
                        mid,
                        json!({"from": role, "kind": kind, "since": at, "pending": m.get("to"), "answered_by": []}),
                    );
                }
                fresh.insert(
                    "waiting".into(),
                    if wm.is_empty() {
                        Value::Null
                    } else {
                        Value::Object(wm)
                    },
                );
            }
            if let Some(t) = trees {
                if str_of(&fresh, "owner") == Some(role) {
                    let mid =
                        str_of(m, "msg_id").map_or_else(|| format!("{role}:{seq}"), str::to_owned);
                    review::publish_review(&mut fresh, role, seq, &mid, t);
                }
            }
        }
        fresh.insert("updated_at".into(), json!(utc_now()));
        self.save(&fresh)
    }

    /// A post that lands only if the session still matches `expect` (see
    /// [`Expect`]); a mismatch is refused with a `STALE` reason and writes
    /// nothing.
    ///
    /// # Errors
    /// A refusal leaves the mailbox as it was.
    pub fn post_guarded(
        &self,
        role: &str,
        a: &PostArgs,
        expect: &Expect,
    ) -> Result<Obj, MeshError> {
        self.post_message(role, a, None, false, Some(expect))
    }

    /// `post`: acknowledge first when asked, then post; a reminder of mail
    /// still unacknowledged goes to stderr.
    ///
    /// # Errors
    /// A refusal ([`MeshError::Refused`]) leaves the mailbox as it was.
    pub fn post(&self, role: &str, a: &PostArgs) -> Result<Out, MeshError> {
        // Addressing and the body are checked before the acknowledgement, so
        // a refused post leaves no acknowledgement behind.
        if let Some(s0) = self.active()? {
            if participants(&s0).iter().any(|p| p == role) {
                self.address(&s0, role, a, false)?;
            }
        }
        if a.body.trim().is_empty() {
            return Err(refused("refusing to post an empty message; a body that failed to render is worse than no post, because the peer treats it as a real turn"));
        }
        if let Some(t) = &a.ack_through {
            let _g = self.state_lock()?;
            let s = self.require(role, true)?;
            self.apply_ack(&s, role, t)?;
        }
        self.post_message(role, a, None, false, None)?;
        let mut out = Out::code(0);
        let mut warn = String::new();
        if let Some(s) = self.active()? {
            if review::snapshot_on(&s) && str_of(&s, "owner") == Some(role) {
                if a.kind == "REVIEW_REQUEST" {
                    let published = review::current_review(&s)
                        .map(|rv| review::trees_from(rv.get("trees")))
                        .unwrap_or_default();
                    let bad = review::problems(&s, &published);
                    if !bad.is_empty() {
                        warn.push_str(&format!(
                            "REVIEW_SNAPSHOT_UNSUPPORTED paths={} (a close will refuse until they are regular files, links or gone)\n",
                            bad.join(",")
                        ));
                    }
                    let steers = self.unresolved_steers(&s, role)?;
                    if !steers.is_empty() {
                        warn.push_str(&format!(
                            "UNRESOLVED_STEER {} (name each in a post: --reply-to it, or its id in the body)\n",
                            steers.join(",")
                        ));
                    }
                } else if let Some(line) = review::review_pending_line(&s) {
                    warn.push_str(&line);
                    warn.push('\n');
                }
            }
        }
        if let Some(s) = self.active()? {
            if schema(&s) == 1 {
                if let Some((x, y)) = self.unacked_range(&s, role)? {
                    out.stderr = format!(
                        "UNACKED peer #{x}..#{y} (post --ack-through N or `ack --through N` once read)\n"
                    );
                }
            } else {
                let u = self.unacked_v2(&s, role)?;
                if !u.is_empty() {
                    let spans: Vec<String> = u
                        .iter()
                        .map(|(snd, x, y)| format!("{snd}:{x}..{snd}:{y}"))
                        .collect();
                    out.stderr = format!(
                        "UNACKED {} (post --ack-through sender:N[,sender:N] or `ack --through ...` once read)\n",
                        spans.join(",")
                    );
                }
            }
        }
        out.stderr = warn + &out.stderr;
        Ok(out)
    }
}
