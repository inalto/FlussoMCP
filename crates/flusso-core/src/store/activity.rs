//! Activity log (reads, executions, auth failures, system events).

use rusqlite::types::Value as SqlValue;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};

use super::{Store, clamp_limit, col_enum, col_enum_opt, col_ts, like_pattern};
use crate::error::{CoreError, Result};
use crate::models::{ActivityEntry, ActivityFilter, NewActivity, Page};
use crate::util::{Timestamp, new_id, now, ts_to_sql};

const COLS: &str =
    "id, ts, api_key_id, api_key_name, kind, tool, summary, ok, error, duration_ms, action_id, origin, actor";

fn row_to_entry(r: &Row<'_>) -> rusqlite::Result<ActivityEntry> {
    Ok(ActivityEntry {
        id: r.get("id")?,
        ts: col_ts(r, "ts")?,
        api_key_id: r.get("api_key_id")?,
        api_key_name: r.get("api_key_name")?,
        kind: col_enum(r, "kind")?,
        tool: r.get("tool")?,
        summary: r.get("summary")?,
        ok: r.get("ok")?,
        error: r.get("error")?,
        duration_ms: r.get::<_, Option<i64>>("duration_ms")?.map(|d| d.max(0) as u64),
        action_id: r.get("action_id")?,
        origin: col_enum_opt(r, "origin")?,
        actor: r.get("actor")?,
    })
}

impl Store {
    /// Appends an entry and returns it (publish it as `AppEvent::ActivityAdded`).
    pub fn insert_activity(&self, new: &NewActivity) -> Result<ActivityEntry> {
        let entry = ActivityEntry {
            id: new_id(),
            ts: now(),
            api_key_id: new.api_key_id.clone(),
            api_key_name: new.api_key_name.clone(),
            kind: new.kind,
            tool: new.tool.clone(),
            summary: new.summary.clone(),
            ok: new.ok,
            error: new.error.clone(),
            duration_ms: new.duration_ms,
            action_id: new.action_id.clone(),
            origin: new.origin,
            actor: new.actor.clone(),
        };
        self.with_conn(|c| {
            c.execute(
                &format!("INSERT INTO activity({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)"),
                params![
                    entry.id,
                    ts_to_sql(&entry.ts),
                    entry.api_key_id,
                    entry.api_key_name,
                    entry.kind.as_str(),
                    entry.tool,
                    entry.summary,
                    entry.ok,
                    entry.error,
                    entry.duration_ms.map(|d| d.min(i64::MAX as u64) as i64),
                    entry.action_id,
                    entry.origin.map(|o| o.as_str()),
                    entry.actor
                ],
            )?;
            Ok(())
        })?;
        Ok(entry)
    }

    pub fn get_activity(&self, id: &str) -> Result<ActivityEntry> {
        self.with_conn(|c| {
            c.query_row(&format!("SELECT {COLS} FROM activity WHERE id = ?1"), [id], row_to_entry)
                .optional()?
                .ok_or_else(|| CoreError::not_found("activity", id))
        })
    }

    /// Filtered, paginated list, newest first. `limit` up to 500 (use pagination for CSV export).
    pub fn list_activity(&self, filter: &ActivityFilter) -> Result<Page<ActivityEntry>> {
        let mut where_ = vec!["1 = 1".to_owned()];
        let mut args: Vec<SqlValue> = Vec::new();
        if !filter.kinds.is_empty() {
            let marks = filter.kinds.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            where_.push(format!("kind IN ({marks})"));
            args.extend(filter.kinds.iter().map(|k| SqlValue::Text(k.as_str().into())));
        }
        if let Some(t) = &filter.tool {
            where_.push("tool = ?".into());
            args.push(SqlValue::Text(t.clone()));
        }
        if let Some(k) = &filter.api_key_id {
            where_.push("api_key_id = ?".into());
            args.push(SqlValue::Text(k.clone()));
        }
        if let Some(ok) = filter.ok {
            where_.push("ok = ?".into());
            args.push(SqlValue::Integer(ok as i64));
        }
        if let Some(a) = &filter.action_id {
            where_.push("action_id = ?".into());
            args.push(SqlValue::Text(a.clone()));
        }
        if let Some(o) = filter.origin {
            where_.push("origin = ?".into());
            args.push(SqlValue::Text(o.as_str().into()));
        }
        if let Some(q) = filter.search.as_deref().map(str::trim).filter(|q| !q.is_empty()) {
            where_.push(
                "(summary LIKE ? ESCAPE '\\' OR tool LIKE ? ESCAPE '\\' OR error LIKE ? ESCAPE '\\' \
                 OR api_key_name LIKE ? ESCAPE '\\' OR actor LIKE ? ESCAPE '\\')"
                    .into(),
            );
            args.extend(std::iter::repeat_n(SqlValue::Text(like_pattern(q)), 5));
        }
        if let Some(t) = &filter.since {
            where_.push("ts >= ?".into());
            args.push(SqlValue::Text(ts_to_sql(t)));
        }
        if let Some(t) = &filter.until {
            where_.push("ts < ?".into());
            args.push(SqlValue::Text(ts_to_sql(t)));
        }
        let where_sql = where_.join(" AND ");
        let limit = clamp_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0);
        self.with_conn(|c| {
            let total: i64 = c.query_row(
                &format!("SELECT COUNT(*) FROM activity WHERE {where_sql}"),
                params_from_iter(args.iter()),
                |r| r.get(0),
            )?;
            let mut st = c.prepare(&format!(
                "SELECT {COLS} FROM activity WHERE {where_sql} ORDER BY ts DESC, id DESC LIMIT {limit} OFFSET {offset}"
            ))?;
            let items =
                st.query_map(params_from_iter(args.iter()), row_to_entry)?.collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Page { items, total: total.max(0) as u64, limit, offset })
        })
    }

    /// Deletes entries older than `before`; returns how many.
    pub fn purge_activity_before(&self, before: Timestamp) -> Result<usize> {
        self.with_conn(|c| Ok(c.execute("DELETE FROM activity WHERE ts < ?1", [ts_to_sql(&before)])?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ActivityKind, ActivityOrigin};
    use crate::store::test_util::store;

    fn entry(kind: ActivityKind, tool: &str, ok: bool) -> NewActivity {
        NewActivity {
            api_key_id: Some("k1".into()),
            api_key_name: Some("Claude".into()),
            kind,
            tool: Some(tool.into()),
            summary: format!("{tool} called"),
            ok,
            error: (!ok).then(|| "boom".into()),
            duration_ms: Some(12),
            action_id: None,
            origin: None,
            actor: None,
        }
    }

    #[test]
    fn insert_list_purge() {
        let s = store();
        let e = s.insert_activity(&entry(ActivityKind::Read, "mail_search", true)).unwrap();
        assert_eq!(s.get_activity(&e.id).unwrap(), e);
        s.insert_activity(&entry(ActivityKind::Execute, "mail_send", false)).unwrap();
        s.insert_activity(&entry(ActivityKind::Auth, "x", false)).unwrap();

        let f = |f: ActivityFilter| s.list_activity(&f).unwrap().total;
        assert_eq!(f(ActivityFilter::default()), 3);
        assert_eq!(
            f(ActivityFilter { kinds: vec![ActivityKind::Read, ActivityKind::Execute], ..Default::default() }),
            2
        );
        assert_eq!(f(ActivityFilter { ok: Some(false), ..Default::default() }), 2);
        assert_eq!(f(ActivityFilter { search: Some("boom".into()), ..Default::default() }), 2);
        assert_eq!(f(ActivityFilter { tool: Some("mail_send".into()), ..Default::default() }), 1);
        assert_eq!(f(ActivityFilter { action_id: Some("no-such-action".into()), ..Default::default() }), 0);
        assert_eq!(f(ActivityFilter { since: Some(now() + chrono::Duration::hours(1)), ..Default::default() }), 0);
        assert_eq!(f(ActivityFilter { until: Some(now() + chrono::Duration::hours(1)), ..Default::default() }), 3);
        let p = s.list_activity(&ActivityFilter { limit: Some(1), ..Default::default() }).unwrap();
        assert_eq!((p.items.len(), p.total, p.limit), (1, 3, 1));

        // origin and actor (rows caused from Telegram)
        let mut t = entry(ActivityKind::Execute, "mail_send", true);
        t.origin = Some(ActivityOrigin::Telegram);
        t.actor = Some("Mario".into());
        let t = s.insert_activity(&t).unwrap();
        assert_eq!(s.get_activity(&t.id).unwrap(), t);
        assert_eq!(f(ActivityFilter { origin: Some(ActivityOrigin::Telegram), ..Default::default() }), 1);
        assert_eq!(f(ActivityFilter { search: Some("mario".into()), ..Default::default() }), 1);
        assert_eq!(s.get_activity(&e.id).unwrap().origin, None);

        assert_eq!(s.purge_activity_before(now() + chrono::Duration::seconds(1)).unwrap(), 4);
        assert_eq!(f(ActivityFilter::default()), 0);
    }
}
