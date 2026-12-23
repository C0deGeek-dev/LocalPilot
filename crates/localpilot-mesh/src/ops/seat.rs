//! The standby seat (spec T-6, T-7): one reviewer seat shared by a pool of
//! accounts, moved by quota.
//!
//! The pool is the required reviewer, who holds the seat, and its standbys.
//! A standby receives no mail. This module decides what mail a pool member is
//! given and what a pause, a recovery or a join does to the seat.
//! Quota readings, the owner's override and changes to the pool are written by
//! the reference harness; the participant honours what they record.

use serde_json::{json, Value};

use super::post::PostArgs;
use super::read::num_at;
use super::unit::add_event;
use super::{
    authority, others, pause_blocks, pauses, refused, seq_of, settle_status, sid, status, str_of,
    strings, Mesh, Obj,
};
use crate::error::MeshError;
use crate::jsonl;
use crate::session::requires;
use crate::PROTOCOL;

const STANDBY: &str = "standby-seat";
const POOL: &str = "standby-pool";
const CHANGE: &str = "standby-change";
const HOST_AGY: &str = "host-agy";

/// How a refusal to address a standby starts.
pub(crate) const NO_MAIL: &str = "STANDBY_NO_MAIL";
/// How the refusal of an outdated seat notice starts.
const SUPERSEDED: &str = "SEAT_NOTICE_SUPERSEDED";

/// Whether the session has one reviewer seat and standbys for it.
pub(crate) fn standby_on(s: &Obj) -> bool {
    requires(s, STANDBY)
}

/// The pool members who do not hold the seat, in pool order.
pub(crate) fn standbys(s: &Obj) -> Vec<String> {
    strings(s.get("authority").and_then(|a| a.get("standby")))
}

/// The seat holder and the standbys; empty outside a standby-seat session.
pub(crate) fn seat_pool(s: &Obj) -> Vec<String> {
    if !standby_on(s) {
        return Vec::new();
    }
    let (_, mut pool, _) = authority(s);
    pool.extend(standbys(s));
    pool
}

/// Everyone `role` may send mail to: the other participants, less the
/// standbys.
pub(crate) fn recipients(s: &Obj, role: &str) -> Vec<String> {
    let sb = standbys(s);
    others(s, role)
        .into_iter()
        .filter(|r| !sb.contains(r))
        .collect()
}

/// Refuse an operation that moves ownership or the seat by hand.
pub(crate) fn refuse_in_seat_session(s: &Obj) -> Result<(), MeshError> {
    if standby_on(s) {
        return Err(refused("ownership and the reviewer seat move only by quota in a standby-seat session; the owner keeps the unit"));
    }
    Ok(())
}

/// The version a writer's first record in this session carries (spec V-2).
pub(crate) fn session_protocol(s: &Obj) -> &'static str {
    if requires(s, CHANGE) {
        "1.8"
    } else if requires(s, POOL) || requires(s, HOST_AGY) {
        "1.7"
    } else if standby_on(s) {
        "1.6"
    } else {
        PROTOCOL
    }
}

/// What becomes of mail visible to a role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Gate {
    Deliver,
    /// Addressed before the role's current stint in the seat: passed over.
    Skip,
    /// The role is on standby: kept, unread, for when it takes the seat.
    Hold,
}

/// The gate for `m`, by the epoch its post was addressed under, so neither a
/// late append nor a crash before `latest` was written lets older mail through.
pub(crate) fn seat_gate(s: &Obj, m: &Obj, role: &str) -> Gate {
    if !seat_pool(s).iter().any(|r| r == role) {
        return Gate::Deliver;
    }
    let since = s
        .get("seat_since")
        .and_then(Value::as_object)
        .map_or(0, |f| num_at(f, role));
    if num_at(m, "epoch") < since {
        Gate::Skip
    } else if standbys(s).iter().any(|r| r == role) {
        Gate::Hold
    } else {
        Gate::Deliver
    }
}

/// Whether the owner's override stands: recorded for exactly the pauses that
/// block the session now (spec T-7).
pub(crate) fn override_applies(s: &Obj) -> bool {
    let Some(given) = s
        .get("pause_override")
        .and_then(|o| o.get("pauses"))
        .and_then(Value::as_object)
    else {
        return false;
    };
    let blocking: Obj = pauses(s)
        .into_iter()
        .filter(|(r, _)| pause_blocks(s, r))
        .map(|(r, p)| (r, p.get("at").cloned().unwrap_or(Value::Null)))
        .collect();
    status(s) == "paused" && *given == blocking
}

/// A seat transition: the line its command prints, and the notice to post once
/// the state lock is released.
pub(crate) struct SeatChange {
    pub line: String,
    notice: PostArgs,
}

impl SeatChange {
    fn new(s: &Obj, line: String, body: String, to: String) -> Self {
        Self {
            line,
            notice: PostArgs {
                kind: "NOTE".into(),
                body,
                to: Some(to),
                seat_epoch: Some(num_at(s, "ownership_epoch")),
                ..PostArgs::default()
            },
        }
    }
}

/// The refusal of a seat notice whose epoch is over.
pub(crate) fn superseded(epoch: i64) -> MeshError {
    refused(format!(
        "{SUPERSEDED} epoch={epoch}: a later seat change posts its own notice"
    ))
}

fn holds_seat(s: &Obj, role: &str) -> bool {
    standby_on(s) && authority(s).1.iter().any(|r| r == role)
}

impl Mesh {
    /// The highest sequence `role` has used: its journal's last record or its
    /// `latest`, whichever is ahead.
    pub(crate) fn journal_head(&self, s: &Obj, role: &str) -> Result<i64, MeshError> {
        let last = self
            .read_obj(&self.mb.latest(sid(s), role))?
            .map_or(0, |l| seq_of(&l));
        let head = jsonl::records(&self.mb.journal(sid(s), role))?
            .last()
            .map_or(0, seq_of);
        Ok(last.max(head))
    }

    /// What every seat transition does: a new epoch, and no review standing,
    /// waits or override carried into it.
    fn seat_reset(&self, s: &mut Obj) -> Result<i64, MeshError> {
        let epoch = num_at(s, "ownership_epoch") + 1;
        let mut floor = Obj::new();
        for r in super::participants(s) {
            floor.insert(r.clone(), json!(self.journal_head(s, &r)?));
        }
        s.insert("ownership_epoch".into(), json!(epoch));
        s.insert("verdict_floor".into(), Value::Object(floor));
        s.insert("waiting".into(), Value::Null);
        s.remove("review");
        s.remove("pause_override");
        settle_status(s);
        Ok(epoch)
    }

    /// Give `to` the seat; `by` is the role whose command moves it.
    fn seat_move(&self, s: &mut Obj, to: &str, why: &str, by: &str) -> Result<String, MeshError> {
        let from = authority(s).1.first().cloned().unwrap_or_default();
        let pool = seat_pool(s);
        let standby: Vec<String> = super::participants(s)
            .into_iter()
            .filter(|r| pool.contains(r) && r != to)
            .collect();
        let mut auth = s
            .get("authority")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        auth.insert("required_reviewers".into(), json!([to]));
        auth.insert("standby".into(), json!(standby));
        s.insert("authority".into(), Value::Object(auth));
        let epoch = self.seat_reset(s)?;
        let mut since = s
            .get("seat_since")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        since.insert(to.to_owned(), json!(epoch));
        s.insert("seat_since".into(), Value::Object(since));
        add_event(
            s,
            "seat-moved",
            by,
            None,
            Some(json!({"from": from, "to": to, "epoch": epoch})),
        );
        Ok(format!(
            "SEAT_MOVED from={from} to={to} reason={why} epoch={epoch}"
        ))
    }

    /// After `role`'s pause is recorded, under the state lock: the holder's
    /// pause gives the seat to the first healthy standby. `first` says the role
    /// was not already paused, so a holder nobody can replace is announced once.
    pub(crate) fn seat_after_pause(
        &self,
        s: &mut Obj,
        role: &str,
        first: bool,
    ) -> Result<Option<SeatChange>, MeshError> {
        if !holds_seat(s, role) {
            return Ok(None);
        }
        let (owner, _, _) = authority(s);
        let sb = standbys(s);
        let pause = pauses(s)
            .get(role)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let resume = str_of(&pause, "resume_at").unwrap_or("-").to_owned();
        for to in &sb {
            if !self.healthy(s, to)? {
                continue;
            }
            let why = if str_of(&pause, "reason") == Some("quota") {
                "quota"
            } else {
                "rate_limited"
            };
            let line = self.seat_move(s, to, why, role)?;
            let body = format!("{line} resume_at={resume}\n{to} holds the reviewer seat. Review standing was reset: send it a new REVIEW_REQUEST.");
            return Ok(Some(SeatChange::new(
                s,
                line,
                body,
                format!("{owner},{to}"),
            )));
        }
        if !first {
            return Ok(None);
        }
        let line = format!(
            "SEAT_HOLDER_OUT role={role} standby={} resume_at={resume}",
            sb.join(",")
        );
        let why = if sb.len() == 1 {
            "The standby cannot take the seat either"
        } else {
            "No standby can take the seat either"
        };
        let body = format!("{line}\n{why}; the session waits for whichever account is back first.");
        Ok(Some(SeatChange::new(s, line, body, owner)))
    }

    /// After the holder's own pause clears, in the same rewrite: no agreement
    /// from before the outage may close the unit.
    pub(crate) fn seat_after_recovery(
        &self,
        s: &mut Obj,
        role: &str,
    ) -> Result<Option<SeatChange>, MeshError> {
        if !holds_seat(s, role) {
            return Ok(None);
        }
        let epoch = self.seat_reset(s)?;
        add_event(
            s,
            "seat-returned",
            role,
            None,
            Some(json!({"to": role, "epoch": epoch})),
        );
        let line = format!("SEAT_HOLDER_BACK role={role} epoch={epoch}");
        let body = format!("{line}\nReview standing was reset: send a new REVIEW_REQUEST.");
        Ok(Some(SeatChange::new(s, line, body, authority(s).0)))
    }

    /// A healthy standby takes the seat from a paused holder, unless a standby
    /// before it in pool order is healthy.
    pub(crate) fn seat_claim(
        &self,
        s: &mut Obj,
        role: &str,
    ) -> Result<Option<SeatChange>, MeshError> {
        let (owner, required, _) = authority(s);
        let sb = standbys(s);
        let holder_out = required.iter().any(|r| pauses(s).contains_key(r));
        if !standby_on(s) || !holder_out || !sb.iter().any(|r| r == role) {
            return Ok(None);
        }
        for r in &sb {
            if self.healthy(s, r)? {
                if r != role {
                    return Ok(None);
                }
                let line = self.seat_move(s, role, "available", role)?;
                let body = format!("{line}\n{role} holds the reviewer seat. Review standing was reset: send it a new REVIEW_REQUEST.");
                return Ok(Some(SeatChange::new(s, line, body, owner)));
            }
        }
        Ok(None)
    }

    /// Post a transition's notice, only while the epoch it left is current;
    /// returns what the command prints on stderr.
    pub(crate) fn post_seat_notice(
        &self,
        s: &Obj,
        role: &str,
        change: &SeatChange,
    ) -> Result<String, MeshError> {
        match self.post_message(role, &change.notice, Some(sid(s)), true, None) {
            Ok(_) => Ok(String::new()),
            Err(MeshError::Refused(why)) if why.starts_with(SUPERSEDED) => Ok(format!("{why}\n")),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::ops::post::Expect;
    use std::path::Path;

    const SID: &str = "20260101T000000Z-abcdef12";

    /// localpilot owns, codex holds the seat since epoch 3, agy stands by.
    fn record() -> Value {
        json!({"session_id": SID, "task": "t", "work_unit": "w", "unit_id": "1-abc",
               "driver": "codex", "owner": "localpilot", "ownership_epoch": 3, "status": "active",
               "phase": "review", "waiting": null, "handoff": null, "vcs": "none",
               "companions": [], "delivery": "ack", "protocol": "1.0", "schema": 2,
               "participants": ["codex", "localpilot", "agy"],
               "requires": ["standby-seat", "host-agy", "standby-change"],
               "authority": {"required_reviewers": ["codex"], "advisers": [], "standby": ["agy"]},
               "seat_since": {"codex": 3}, "pauses": {}})
    }

    fn obj(v: Value) -> Obj {
        v.as_object().unwrap().clone()
    }

    fn mesh(root: &Path) -> Mesh {
        let mb = root.join(".pair-programming");
        let sd = mb.join("sessions").join(SID);
        std::fs::create_dir_all(sd.join("journal")).unwrap();
        std::fs::write(sd.join("session.v2.json"), record().to_string()).unwrap();
        std::fs::write(
            mb.join("active.json"),
            format!(
                "{}{SID}: see active.v2.json.\n",
                crate::layout::SENTINEL_PREFIX
            ),
        )
        .unwrap();
        std::fs::write(
            mb.join("active.v2.json"),
            json!({"session_id": SID, "status": "active", "schema": 2,
                   "participants": ["codex", "localpilot", "agy"]})
            .to_string(),
        )
        .unwrap();
        Mesh::at(root, "flag")
    }

    fn note(to: &str) -> PostArgs {
        PostArgs {
            kind: "NOTE".into(),
            body: "text".into(),
            to: Some(to.into()),
            ..PostArgs::default()
        }
    }

    #[test]
    fn the_gate_skips_mail_from_before_the_stint_and_holds_a_standbys() {
        let s = obj(record());
        let gate = |epoch: i64, role: &str| seat_gate(&s, &obj(json!({"epoch": epoch})), role);
        assert_eq!(gate(2, "codex"), Gate::Skip);
        assert_eq!(gate(3, "codex"), Gate::Deliver);
        assert_eq!(gate(3, "agy"), Gate::Hold);
        assert_eq!(gate(0, "localpilot"), Gate::Deliver, "the owner is outside");
        let mut plain = s.clone();
        plain.remove("requires");
        assert_eq!(
            seat_gate(&plain, &obj(json!({"epoch": 0})), "codex"),
            Gate::Deliver
        );
    }

    #[test]
    fn an_override_stands_only_for_the_pauses_it_was_given_for() {
        let mut s = obj(record());
        s.insert("status".into(), json!("paused"));
        s.insert(
            "pauses".into(),
            json!({"codex": {"at": "A"}, "agy": {"at": "B"}}),
        );
        assert!(!override_applies(&s), "none recorded");
        s.insert("pause_override".into(), json!({"pauses": {"codex": "A"}}));
        assert!(override_applies(&s), "a standby's pause does not block");
        s.insert("pauses".into(), json!({"codex": {"at": "C"}}));
        assert!(!override_applies(&s), "a new pause needs a new override");
    }

    #[test]
    fn a_guarded_post_to_a_role_now_on_standby_is_stale() {
        // Bug it prevents: the participant loop ending on a refusal because
        // the seat moved while its model was working.
        let dir = tempfile::tempdir().unwrap();
        let m = mesh(dir.path());
        let plain = m.post("localpilot", &note("agy")).unwrap_err().to_string();
        assert!(plain.starts_with(NO_MAIL), "{plain}");
        let expect = Expect {
            session_id: SID.into(),
            unit_id: Some("1-abc".into()),
            reviewer: false,
            owner: true,
        };
        let guarded = m
            .post_guarded("localpilot", &note("agy"), &expect)
            .unwrap_err()
            .to_string();
        assert!(guarded.starts_with("STALE "), "{guarded}");
        assert_eq!(m.reachable("localpilot").unwrap(), "codex");
    }

    #[test]
    fn a_seat_notice_is_posted_only_in_the_epoch_it_announces() {
        let dir = tempfile::tempdir().unwrap();
        let m = mesh(dir.path());
        let mut then = obj(record());
        then.insert("ownership_epoch".into(), json!(2));
        let late = SeatChange::new(&then, "L".into(), "late".into(), "localpilot".into());
        let err = m.post_seat_notice(&then, "codex", &late).unwrap();
        assert!(err.starts_with("SEAT_NOTICE_SUPERSEDED epoch=2"), "{err}");
        let s = obj(record());
        let current = SeatChange::new(&s, "L".into(), "current".into(), "localpilot".into());
        assert_eq!(m.post_seat_notice(&s, "codex", &current).unwrap(), "");
        let posted = jsonl::records(&m.mb.journal(SID, "codex")).unwrap();
        assert_eq!(posted.len(), 1);
        assert_eq!(str_of(&posted[0], "body"), Some("current"));
        assert_eq!(str_of(&posted[0], "protocol"), Some("1.8"));
        assert_eq!(num_at(&posted[0], "epoch"), 3);
    }
}
