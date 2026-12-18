//! Actions (approval queue). Every state change is a conditional UPDATE on the current
//! status and reports whether the row changed, so concurrent deciders cannot both win and
//! an action can never execute twice.

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use serde_json::Value;

use super::{
    Store, clamp_limit, col_enum, col_enum_opt, col_json, col_json_opt, col_ts, col_ts_opt, like_pattern, ts_opt_sql,
};
use crate::error::{CoreError, Result};
use crate::models::{
    Action, ActionArgsUpdate, ActionCounts, ActionFilter, ActionStatus, DecidedBy, Decider, NewAction, Page,
};
use crate::util::{Timestamp, new_id, now, ts_to_sql};

const COLS: &str = "id, created_at, api_key_id, api_key_name, tool, args, original_args, summary, preview, \
    resource_kind, resource_id, resource_label, status, decided_at, decided_by, decision_note, result, error, \
    executed_at, expires_at, decided_by_name";

/// Error stored on actions interrupted by an app restart.
pub const INTERRUPTED_ERROR: &str = "interrupted: FlussoMCP stopped before the action completed";

fn row_to_action(r: &Row<'_>) -> rusqlite::Result<Action> {
    let decided_by: Option<String> = r.get("decided_by")?;
    Ok(Action {
        id: r.get("id")?,
        created_at: col_ts(r, "created_at")?,
        api_key_id: r.get("api_key_id")?,
        api_key_name: r.get("api_key_name")?,
        tool: r.get("tool")?,
        args: col_json(r, "args")?,
        original_args: col_json_opt(r, "original_args")?,
        summary: r.get("summary")?,
        preview: col_json_opt(r, "preview")?,
        resource_kind: col_enum_opt(r, "resource_kind")?,
        resource_id: r.get("resource_id")?,
        resource_label: r.get("resource_label")?,
        status: col_enum(r, "status")?,
        decided_at: col_ts_opt(r, "decided_at")?,
        decided_by: decided_by.as_deref().and_then(DecidedBy::parse),
        decided_by_name: r.get("decided_by_name")?,
        decision_note: r.get("decision_note")?,
        result: col_json_opt(r, "result")?,
        error: r.get("error")?,
        executed_at: col_ts_opt(r, "executed_at")?,
        expires_at: col_ts_opt(r, "expires_at")?,
    })
}

fn json_opt<T: serde::Serialize>(v: &Option<T>) -> Result<Option<String>> {
    v.as_ref().map(serde_json::to_string).transpose().map_err(Into::into)
}

pub(crate) fn get_action_conn(c: &Connection, id: &str) -> Result<Action> {
    c.query_row(&format!("SELECT {COLS} FROM actions WHERE id = ?1"), [id], row_to_action)
        .optional()?
        .ok_or_else(|| CoreError::not_found("action", id))
}

fn counts_conn(c: &Connection) -> Result<ActionCounts> {
    let mut counts = ActionCounts::default();
    let mut st = c.prepare_cached("SELECT status, COUNT(*) FROM actions GROUP BY status")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64)))?;
    for row in rows {
        let (status, n) = row?;
        match status.parse::<ActionStatus>() {
            Ok(ActionStatus::Pending) => counts.pending = n,
            Ok(ActionStatus::Approved) => counts.approved = n,
            Ok(ActionStatus::Executing) => counts.executing = n,
            Ok(ActionStatus::Done) => counts.done = n,
            Ok(ActionStatus::Failed) => counts.failed = n,
            Ok(ActionStatus::Rejected) => counts.rejected = n,
            Ok(ActionStatus::Expired) => counts.expired = n,
            Ok(ActionStatus::Cancelled) => counts.cancelled = n,
            Err(_) => {}
        }
    }
    Ok(counts)
}

impl Store {
    /// Inserts an action: `pending`, or `approved` right away when `decision` is set.
    pub fn insert_action(&self, new: &NewAction) -> Result<Action> {
        let id = new_id();
        let ts = now();
        let (status, decided_at, decided_by) = match &new.decision {
            Some(d) => (ActionStatus::Approved, Some(ts), Some(d.to_db())),
            None => (ActionStatus::Pending, None, None),
        };
        self.with_conn(|c| {
            c.execute(
                &format!(
                    "INSERT INTO actions({COLS}) VALUES (?1,?2,?3,?4,?5,?6,NULL,?7,?8,?9,?10,?11,?12,?13,?14,NULL,NULL,NULL,NULL,?15,NULL)"
                ),
                params![
                    id, ts_to_sql(&ts), new.api_key_id, new.api_key_name, new.tool, serde_json::to_string(&new.args)?,
                    new.summary, json_opt(&new.preview)?, new.resource_kind.map(|k| k.as_str()), new.resource_id,
                    new.resource_label, status.as_str(), ts_opt_sql(&decided_at), decided_by, ts_opt_sql(&new.expires_at)
                ],
            )?;
            get_action_conn(c, &id)
        })
    }

    pub fn get_action(&self, id: &str) -> Result<Action> {
        self.with_conn(|c| get_action_conn(c, id))
    }

    /// Filtered, paginated list (newest first unless `oldest_first`).
    pub fn list_actions(&self, filter: &ActionFilter) -> Result<Page<Action>> {
        let mut where_ = vec!["1 = 1".to_owned()];
        let mut args: Vec<SqlValue> = Vec::new();
        if !filter.statuses.is_empty() {
            let marks = filter.statuses.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            where_.push(format!("status IN ({marks})"));
            args.extend(filter.statuses.iter().map(|s| SqlValue::Text(s.as_str().into())));
        }
        if let Some(tool) = &filter.tool {
            where_.push("tool = ?".into());
            args.push(SqlValue::Text(tool.clone()));
        }
        if let Some(k) = &filter.api_key_id {
            where_.push("api_key_id = ?".into());
            args.push(SqlValue::Text(k.clone()));
        }
        if let Some(tag) = &filter.tag_id {
            where_.push("tool IN (SELECT target_id FROM taggings WHERE target_kind = 'tool' AND tag_id = ?)".into());
            args.push(SqlValue::Text(tag.clone()));
        }
        if let Some(q) = filter.search.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            where_.push(
                "(summary LIKE ? ESCAPE '\\' OR tool LIKE ? ESCAPE '\\' OR resource_label LIKE ? ESCAPE '\\' \
                 OR api_key_name LIKE ? ESCAPE '\\')"
                    .into(),
            );
            let p = like_pattern(q);
            args.extend(std::iter::repeat_n(SqlValue::Text(p), 4));
        }
        let where_sql = where_.join(" AND ");
        let limit = clamp_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0);
        let order = if filter.oldest_first { "ASC" } else { "DESC" };
        self.with_conn(|c| {
            let total: i64 =
                c.query_row(&format!("SELECT COUNT(*) FROM actions WHERE {where_sql}"), params_from_iter(args.iter()), |r| r.get(0))?;
            let mut st = c.prepare(&format!(
                "SELECT {COLS} FROM actions WHERE {where_sql} ORDER BY created_at {order}, id {order} LIMIT {limit} OFFSET {offset}"
            ))?;
            let items = st.query_map(params_from_iter(args.iter()), row_to_action)?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Page { items, total: total.max(0) as u64, limit, offset })
        })
    }

    /// Number of actions per status.
    pub fn action_counts(&self) -> Result<ActionCounts> {
        self.with_conn(counts_conn)
    }

    /// `pending -> approved` (atomic). Returns `false` if the action was not pending anymore
    /// or is past its expiry.
    pub fn approve_action(&self, id: &str, who: &Decider, note: Option<&str>) -> Result<bool> {
        let ts = ts_to_sql(&now());
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET status = 'approved', decided_at = ?2, decided_by = ?3, decision_note = ?4,
                        decided_by_name = ?5
                 WHERE id = ?1 AND status = 'pending' AND (expires_at IS NULL OR expires_at > ?2)",
                params![id, ts, who.by.to_db(), note, who.name],
            )? == 1)
        })
    }

    /// `pending -> rejected` (atomic). `note` is returned to the AI.
    pub fn reject_action(&self, id: &str, who: &Decider, note: Option<&str>) -> Result<bool> {
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET status = 'rejected', decided_at = ?2, decided_by = ?3, decision_note = ?4,
                        decided_by_name = ?5
                 WHERE id = ?1 AND status = 'pending'",
                params![id, ts_to_sql(&now()), who.by.to_db(), note, who.name],
            )? == 1)
        })
    }

    /// `pending -> cancelled`. With `api_key_id` set, only actions created by that key.
    pub fn cancel_action(&self, id: &str, api_key_id: Option<&str>, note: Option<&str>) -> Result<bool> {
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET status = 'cancelled', decided_at = ?2, decided_by = 'system', decision_note = ?4
                 WHERE id = ?1 AND status = 'pending' AND (?3 IS NULL OR api_key_id = ?3)",
                params![id, ts_to_sql(&now()), api_key_id, note],
            )? == 1)
        })
    }

    /// `approved -> executing` (atomic): only the caller that gets `true` may execute.
    pub fn mark_action_executing(&self, id: &str) -> Result<bool> {
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET status = 'executing', executed_at = ?2 WHERE id = ?1 AND status = 'approved'",
                params![id, ts_to_sql(&now())],
            )? == 1)
        })
    }

    /// `executing -> done` with the result, or `executing -> failed` with the error.
    pub fn complete_action(&self, id: &str, outcome: std::result::Result<&Value, &str>) -> Result<bool> {
        let (status, result, error) = match outcome {
            Ok(v) => (ActionStatus::Done, Some(serde_json::to_string(v)?), None),
            Err(e) => (ActionStatus::Failed, None, Some(e.to_owned())),
        };
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET status = ?2, result = ?3, error = ?4 WHERE id = ?1 AND status = 'executing'",
                params![id, status.as_str(), result, error],
            )? == 1)
        })
    }

    /// Replaces the arguments of a pending action (edit before approve). The first original
    /// arguments are kept in `original_args`.
    pub fn update_pending_action_args(&self, id: &str, upd: &ActionArgsUpdate) -> Result<bool> {
        self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE actions SET original_args = COALESCE(original_args, args), args = ?2, summary = ?3,
                        preview = ?4, resource_kind = ?5, resource_id = ?6, resource_label = ?7
                 WHERE id = ?1 AND status = 'pending'",
                params![
                    id,
                    serde_json::to_string(&upd.args)?,
                    upd.summary,
                    json_opt(&upd.preview)?,
                    upd.resource_kind.map(|k| k.as_str()),
                    upd.resource_id,
                    upd.resource_label
                ],
            )? == 1)
        })
    }

    /// Marks pending actions past `expires_at` as `expired`; returns their ids.
    pub fn expire_overdue_actions(&self, at: Timestamp) -> Result<Vec<String>> {
        let ts = ts_to_sql(&at);
        self.with_conn(|c| {
            let mut st = c.prepare(
                "UPDATE actions SET status = 'expired', decided_at = ?1, decided_by = 'system'
                 WHERE status = 'pending' AND expires_at IS NOT NULL AND expires_at <= ?1 RETURNING id",
            )?;
            Ok(st.query_map([ts], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?)
        })
    }

    /// At startup: actions left `executing` (or `approved` but never started) become `failed`
    /// with [`INTERRUPTED_ERROR`]. Returns their ids.
    pub fn fail_stale_actions(&self) -> Result<Vec<String>> {
        self.with_conn(|c| {
            let mut st = c.prepare(
                "UPDATE actions SET status = 'failed', error = ?1 WHERE status IN ('executing', 'approved') RETURNING id",
            )?;
            Ok(st.query_map([INTERRUPTED_ERROR], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?)
        })
    }

    /// Cancels every pending action requested by an API key (the key was revoked or deleted):
    /// they can no longer be approved by mistake. Returns their ids.
    pub fn cancel_pending_actions_of_key(&self, api_key_id: &str, note: &str) -> Result<Vec<String>> {
        self.with_conn(|c| cancel_pending_of_key(c, api_key_id, note))
    }

    /// Deletes actions in a final state created before `before`. Returns how many.
    pub fn purge_actions_before(&self, before: Timestamp) -> Result<usize> {
        self.with_conn(|c| {
            Ok(c.execute(
                "DELETE FROM actions WHERE created_at < ?1
                 AND status IN ('done', 'failed', 'rejected', 'expired', 'cancelled')",
                [ts_to_sql(&before)],
            )?)
        })
    }
}

pub(crate) fn cancel_pending_of_key(c: &Connection, api_key_id: &str, note: &str) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "UPDATE actions SET status = 'cancelled', decided_at = ?2, decided_by = 'system', decision_note = ?3
         WHERE api_key_id = ?1 AND status = 'pending' RETURNING id",
    )?;
    Ok(st
        .query_map(params![api_key_id, ts_to_sql(&now()), note], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?)
}

/// Note stored on actions voided by a backup restore.
pub const RESTORED_NOTE: &str = "Annullata: il database è stato ripristinato da un backup";

/// After a backup restore: every action that was not final when the backup was taken is
/// cancelled (`decided_by = system`), so an action that already ran after the backup cannot
/// come back as `pending` and be approved (and executed) a second time. Returns how many.
pub(crate) fn void_unfinished_actions(c: &Connection) -> Result<usize> {
    Ok(c.execute(
        "UPDATE actions SET status = 'cancelled', decided_at = ?1, decided_by = 'system', decision_note = ?2
         WHERE status IN ('pending', 'approved', 'executing')",
        params![ts_to_sql(&now()), RESTORED_NOTE],
    )?)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::{ActionPreview, OperationPreview, ResourceKind, TAG_FILE_ID, TagTargetKind};
    use crate::store::test_util::store;
    use serde_json::json;

    pub fn new_action(tool: &str) -> NewAction {
        NewAction {
            api_key_id: Some("k1".into()),
            api_key_name: Some("Claude".into()),
            tool: tool.into(),
            args: json!({"path": "a.txt"}),
            summary: format!("Run {tool} on a.txt"),
            preview: Some(ActionPreview::Operation(OperationPreview {
                title: "Delete".into(),
                fields: vec![],
                items: vec!["a.txt".into()],
                destructive: true,
                destructive_permanent: false,
            })),
            resource_kind: Some(ResourceKind::Folder),
            resource_id: Some("f1".into()),
            resource_label: Some("Docs".into()),
            expires_at: Some(now() + chrono::Duration::hours(1)),
            decision: None,
        }
    }

    #[test]
    fn lifecycle_and_atomicity() {
        let s = store();
        let a = s.insert_action(&new_action("files_delete")).unwrap();
        assert_eq!(a.status, ActionStatus::Pending);
        assert_eq!(s.get_action(&a.id).unwrap(), a);

        // edit before approve keeps the first original args
        let upd = ActionArgsUpdate {
            args: json!({"path": "b.txt"}),
            summary: "b".into(),
            preview: None,
            resource_kind: a.resource_kind,
            resource_id: a.resource_id.clone(),
            resource_label: a.resource_label.clone(),
        };
        assert!(s.update_pending_action_args(&a.id, &upd).unwrap());
        let upd2 = ActionArgsUpdate { args: json!({"path": "c.txt"}), ..upd.clone() };
        assert!(s.update_pending_action_args(&a.id, &upd2).unwrap());
        let e = s.get_action(&a.id).unwrap();
        assert_eq!(e.args, json!({"path": "c.txt"}));
        assert_eq!(e.original_args, Some(json!({"path": "a.txt"})));

        // only one approver wins, even from many threads
        let winners: usize = (0..8)
            .map(|_| {
                let s = s.clone();
                let id = a.id.clone();
                std::thread::spawn(move || s.approve_action(&id, &Decider::user(), None).unwrap())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap() as usize)
            .sum();
        assert_eq!(winners, 1);
        assert!(!s.reject_action(&a.id, &Decider::user(), None).unwrap());
        assert!(!s.update_pending_action_args(&a.id, &upd).unwrap());

        assert!(s.mark_action_executing(&a.id).unwrap());
        assert!(!s.mark_action_executing(&a.id).unwrap(), "never executes twice");
        assert!(s.complete_action(&a.id, Ok(&json!({"ok": true}))).unwrap());
        assert!(!s.complete_action(&a.id, Err("x")).unwrap());
        let done = s.get_action(&a.id).unwrap();
        assert_eq!(done.status, ActionStatus::Done);
        assert_eq!(done.decided_by, Some(DecidedBy::User));
        assert_eq!(done.decided_by_name, None);
        assert!(done.executed_at.is_some());

        // a decision from Telegram keeps the approver's name
        let who = Decider { by: DecidedBy::Telegram("ap1".into()), name: Some("Mario".into()) };
        let t = s.insert_action(&new_action("mail_send")).unwrap();
        assert!(s.approve_action(&t.id, &who, None).unwrap());
        let t = s.get_action(&t.id).unwrap();
        assert_eq!(t.decided_by, Some(DecidedBy::Telegram("ap1".into())));
        assert_eq!(t.decided_by_name.as_deref(), Some("Mario"));
        let r = s.insert_action(&new_action("mail_send")).unwrap();
        assert!(s.reject_action(&r.id, &who, None).unwrap());
        assert_eq!(s.get_action(&r.id).unwrap().decided_by_name.as_deref(), Some("Mario"));
    }

    #[test]
    fn auto_decision_reject_cancel_expire_stale() {
        let s = store();
        let mut n = new_action("mail_send");
        n.decision = Some(DecidedBy::Rule("r1".into()));
        let auto = s.insert_action(&n).unwrap();
        assert_eq!(auto.status, ActionStatus::Approved);
        assert_eq!(auto.decided_by, Some(DecidedBy::Rule("r1".into())));

        let r = s.insert_action(&new_action("mail_send")).unwrap();
        assert!(s.reject_action(&r.id, &Decider::user(), Some("no")).unwrap());
        assert_eq!(s.get_action(&r.id).unwrap().decision_note.as_deref(), Some("no"));

        let c = s.insert_action(&new_action("mail_send")).unwrap();
        assert!(!s.cancel_action(&c.id, Some("other-key"), None).unwrap());
        assert!(s.cancel_action(&c.id, Some("k1"), None).unwrap());

        let mut old = new_action("mail_move");
        old.expires_at = Some(now() - chrono::Duration::minutes(1));
        let o = s.insert_action(&old).unwrap();
        assert!(!s.approve_action(&o.id, &Decider::user(), None).unwrap(), "overdue cannot be approved");
        assert_eq!(s.expire_overdue_actions(now()).unwrap(), vec![o.id.clone()]);
        assert_eq!(s.get_action(&o.id).unwrap().status, ActionStatus::Expired);

        let x = s.insert_action(&new_action("files_write")).unwrap();
        assert!(s.approve_action(&x.id, &Decider::user(), None).unwrap());
        assert!(s.mark_action_executing(&x.id).unwrap());
        let stale = s.fail_stale_actions().unwrap();
        assert_eq!(stale.len(), 2, "the executing one and the approved auto one");
        assert_eq!(s.get_action(&x.id).unwrap().error.as_deref(), Some(INTERRUPTED_ERROR));

        let counts = s.action_counts().unwrap();
        assert_eq!((counts.pending, counts.failed, counts.rejected, counts.cancelled, counts.expired), (0, 2, 1, 1, 1));
        assert_eq!(s.purge_actions_before(now() + chrono::Duration::seconds(1)).unwrap(), 5);
    }

    #[test]
    fn list_filters_and_pagination() {
        let s = store();
        s.set_tags_for_target(TagTargetKind::Tool, "files_write", &[TAG_FILE_ID.into()]).unwrap();
        for i in 0..5 {
            let mut n = new_action(if i % 2 == 0 { "files_write" } else { "mail_send" });
            n.summary = format!("item {i} 100%");
            if i == 4 {
                n.api_key_id = Some("k2".into());
            }
            s.insert_action(&n).unwrap();
        }
        let all = s.list_actions(&ActionFilter::default()).unwrap();
        assert_eq!(all.total, 5);
        assert!(all.items[0].created_at >= all.items[4].created_at);

        let page = s
            .list_actions(&ActionFilter { limit: Some(2), offset: Some(2), oldest_first: true, ..Default::default() })
            .unwrap();
        assert_eq!((page.total, page.items.len()), (5, 2));
        assert_eq!(page.items[0].summary, "item 2 100%");

        let f = |f: ActionFilter| s.list_actions(&f).unwrap().total;
        assert_eq!(f(ActionFilter { tool: Some("mail_send".into()), ..Default::default() }), 2);
        assert_eq!(f(ActionFilter { tag_id: Some(TAG_FILE_ID.into()), ..Default::default() }), 3);
        assert_eq!(f(ActionFilter { api_key_id: Some("k2".into()), ..Default::default() }), 1);
        assert_eq!(f(ActionFilter { search: Some("ITEM 3".into()), ..Default::default() }), 1);
        assert_eq!(f(ActionFilter { search: Some("0%".into()), ..Default::default() }), 5);
        assert_eq!(f(ActionFilter { search: Some("files_".into()), ..Default::default() }), 3, "matches tool names");
        assert_eq!(f(ActionFilter { search: Some("m_".into()), ..Default::default() }), 0, "'_' is literal");
        assert_eq!(f(ActionFilter { statuses: vec![ActionStatus::Pending], ..Default::default() }), 5);
        assert_eq!(
            f(ActionFilter { statuses: vec![ActionStatus::Done, ActionStatus::Failed], ..Default::default() }),
            0
        );
    }
}
