//! Guidelines ("linee guida"): prompts given to the AI, global or attached to tags.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::folders::reorder;
use super::tags::{delete_target_tags, load_tag_map, load_target_tags, set_target_tags};
use super::{Store, col_enum, col_ts, non_empty};
use crate::error::{CoreError, Result};
use crate::models::{Guideline, GuidelineInput, GuidelineScope, TagTargetKind};
use crate::util::{new_id, now, ts_to_sql};

const COLS: &str = "id, title, body, scope, enabled, sort, created_at, updated_at";

fn row_to_guideline(r: &Row<'_>) -> rusqlite::Result<Guideline> {
    Ok(Guideline {
        id: r.get("id")?,
        title: r.get("title")?,
        body: r.get("body")?,
        scope: col_enum(r, "scope")?,
        enabled: r.get("enabled")?,
        sort: r.get("sort")?,
        created_at: col_ts(r, "created_at")?,
        updated_at: col_ts(r, "updated_at")?,
        tag_ids: Vec::new(),
    })
}

fn validate(input: &GuidelineInput) -> Result<(String, String)> {
    let title = non_empty(&input.title, "title")?;
    let body = non_empty(&input.body, "text")?;
    if input.scope == GuidelineScope::Tags && input.tag_ids.is_empty() {
        return Err(CoreError::InvalidInput("a guideline scoped to tags needs at least one tag".into()));
    }
    Ok((title, body))
}

pub(crate) fn insert_guideline(c: &Connection, g: &Guideline) -> Result<()> {
    c.execute(
        &format!("INSERT INTO guidelines({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)"),
        params![
            g.id,
            g.title,
            g.body,
            g.scope.as_str(),
            g.enabled,
            g.sort,
            ts_to_sql(&g.created_at),
            ts_to_sql(&g.updated_at)
        ],
    )
    .map_err(|e| super::map_constraint(e, "guideline"))?;
    Ok(())
}

fn get_conn(c: &Connection, id: &str) -> Result<Guideline> {
    let mut g = c
        .query_row(&format!("SELECT {COLS} FROM guidelines WHERE id = ?1"), [id], row_to_guideline)
        .optional()?
        .ok_or_else(|| CoreError::not_found("guideline", id))?;
    g.tag_ids = load_target_tags(c, TagTargetKind::Guideline, id)?;
    Ok(g)
}

impl Store {
    /// All guidelines in display order.
    pub fn list_guidelines(&self) -> Result<Vec<Guideline>> {
        self.with_conn(|c| {
            let tags = load_tag_map(c, TagTargetKind::Guideline)?;
            let mut st = c.prepare(&format!("SELECT {COLS} FROM guidelines ORDER BY sort, created_at"))?;
            let mut out = st.query_map([], row_to_guideline)?.collect::<rusqlite::Result<Vec<_>>>()?;
            for g in &mut out {
                g.tag_ids = tags.get(&g.id).cloned().unwrap_or_default();
            }
            Ok(out)
        })
    }

    pub fn get_guideline(&self, id: &str) -> Result<Guideline> {
        self.with_conn(|c| get_conn(c, id))
    }

    /// Creates a guideline at the end of the list. Global guidelines ignore `tag_ids`.
    pub fn create_guideline(&self, input: &GuidelineInput) -> Result<Guideline> {
        let (title, body) = validate(input)?;
        self.with_tx(|tx| {
            let sort: i64 = tx.query_row("SELECT COALESCE(MAX(sort), -1) + 1 FROM guidelines", [], |r| r.get(0))?;
            let ts = now();
            let g = Guideline {
                id: new_id(),
                title,
                body,
                scope: input.scope,
                enabled: input.enabled,
                sort,
                created_at: ts,
                updated_at: ts,
                tag_ids: Vec::new(),
            };
            insert_guideline(tx, &g)?;
            let tags: &[String] = if input.scope == GuidelineScope::Tags { &input.tag_ids } else { &[] };
            set_target_tags(tx, TagTargetKind::Guideline, &g.id, tags)?;
            get_conn(tx, &g.id)
        })
    }

    pub fn update_guideline(&self, id: &str, input: &GuidelineInput) -> Result<Guideline> {
        let (title, body) = validate(input)?;
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE guidelines SET title=?2, body=?3, scope=?4, enabled=?5, updated_at=?6 WHERE id=?1",
                params![id, title, body, input.scope.as_str(), input.enabled, ts_to_sql(&now())],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("guideline", id));
            }
            let tags: &[String] = if input.scope == GuidelineScope::Tags { &input.tag_ids } else { &[] };
            set_target_tags(tx, TagTargetKind::Guideline, id, tags)?;
            get_conn(tx, id)
        })
    }

    pub fn set_guideline_enabled(&self, id: &str, enabled: bool) -> Result<Guideline> {
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE guidelines SET enabled=?2, updated_at=?3 WHERE id=?1",
                params![id, enabled, ts_to_sql(&now())],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("guideline", id));
            }
            get_conn(tx, id)
        })
    }

    pub fn delete_guideline(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            if tx.execute("DELETE FROM guidelines WHERE id = ?1", [id])? == 0 {
                return Err(CoreError::not_found("guideline", id));
            }
            delete_target_tags(tx, TagTargetKind::Guideline, id)
        })
    }

    /// Sets the order: `ids[0]` first; unlisted guidelines follow in their current order.
    pub fn reorder_guidelines(&self, ids: &[String]) -> Result<Vec<Guideline>> {
        self.with_tx(|tx| reorder(tx, "guidelines", ids))?;
        self.list_guidelines()
    }

    /// Enabled guidelines that apply to a set of tags: every `global` one plus every
    /// `tags` one sharing at least one tag with `tag_ids`. In display order.
    pub fn applicable_guidelines(&self, tag_ids: &[String]) -> Result<Vec<Guideline>> {
        Ok(self
            .list_guidelines()?
            .into_iter()
            .filter(|g| {
                g.enabled
                    && match g.scope {
                        GuidelineScope::Global => true,
                        GuidelineScope::Tags => g.tag_ids.iter().any(|t| tag_ids.contains(t)),
                    }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{TAG_EMAIL_ID, TAG_FILE_ID};
    use crate::store::test_util::store;

    fn input(title: &str, scope: GuidelineScope, tags: &[&str]) -> GuidelineInput {
        GuidelineInput {
            title: title.into(),
            body: format!("Body of {title}"),
            scope,
            enabled: true,
            tag_ids: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    #[test]
    fn crud_reorder_applicable() {
        let s = store();
        let g1 = s.create_guideline(&input("Tono", GuidelineScope::Global, &[TAG_EMAIL_ID])).unwrap();
        assert!(g1.tag_ids.is_empty(), "global ignores tags");
        let g2 = s.create_guideline(&input("Firma", GuidelineScope::Tags, &[TAG_EMAIL_ID])).unwrap();
        let g3 = s.create_guideline(&input("Percorsi", GuidelineScope::Tags, &[TAG_FILE_ID])).unwrap();
        assert!(s.create_guideline(&input("X", GuidelineScope::Tags, &[])).is_err());
        assert_eq!((g1.sort, g2.sort, g3.sort), (0, 1, 2));

        let ids = |v: Vec<Guideline>| v.into_iter().map(|g| g.id).collect::<Vec<_>>();
        assert_eq!(ids(s.applicable_guidelines(&[TAG_EMAIL_ID.into()]).unwrap()), vec![g1.id.clone(), g2.id.clone()]);
        assert_eq!(ids(s.applicable_guidelines(&[]).unwrap()), vec![g1.id.clone()]);

        let order = ids(s.reorder_guidelines(&[g3.id.clone(), g1.id.clone()]).unwrap());
        assert_eq!(order, vec![g3.id.clone(), g1.id.clone(), g2.id.clone()]);

        s.set_guideline_enabled(&g1.id, false).unwrap();
        assert_eq!(ids(s.applicable_guidelines(&[TAG_FILE_ID.into()]).unwrap()), vec![g3.id.clone()]);

        let u = s.update_guideline(&g2.id, &input("Firma 2", GuidelineScope::Tags, &[TAG_FILE_ID])).unwrap();
        assert_eq!(u.tag_ids, vec![TAG_FILE_ID]);
        assert_eq!(u.title, "Firma 2");
        s.delete_guideline(&g2.id).unwrap();
        assert_eq!(s.list_guidelines().unwrap().len(), 2);
        assert!(s.tags_for_target(TagTargetKind::Guideline, &g2.id).unwrap().is_empty());
    }
}
