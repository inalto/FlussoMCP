//! Tool settings (enabled + approval policy) and auto rules.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::tags::set_target_tags;
use super::{Store, col_enum, col_enum_opt, col_ts, trim_opt};
use crate::error::{CoreError, Result};
use crate::models::{
    AutoRule, AutoRuleInput, ResourceKind, RuleFromAction, TagTargetKind, ToolRegistration, ToolSettings,
    ToolSettingsPatch,
};
use crate::util::{new_id, now, ts_to_sql};

const RULE_COLS: &str = "id, tool, api_key_id, resource_kind, resource_id, note, enabled, created_at, hits";

fn row_to_settings(r: &Row<'_>) -> rusqlite::Result<ToolSettings> {
    Ok(ToolSettings { tool: r.get("tool")?, enabled: r.get("enabled")?, approval: col_enum(r, "approval")? })
}

fn row_to_rule(r: &Row<'_>) -> rusqlite::Result<AutoRule> {
    Ok(AutoRule {
        id: r.get("id")?,
        tool: r.get("tool")?,
        api_key_id: r.get("api_key_id")?,
        resource_kind: col_enum_opt(r, "resource_kind")?,
        resource_id: r.get("resource_id")?,
        note: r.get("note")?,
        enabled: r.get("enabled")?,
        created_at: col_ts(r, "created_at")?,
        hits: r.get::<_, i64>("hits")?.max(0) as u64,
    })
}

pub(crate) fn upsert_tool_settings(c: &Connection, s: &ToolSettings) -> Result<()> {
    c.execute(
        "INSERT INTO tool_settings(tool, enabled, approval) VALUES (?1, ?2, ?3)
         ON CONFLICT(tool) DO UPDATE SET enabled = excluded.enabled, approval = excluded.approval",
        params![s.tool, s.enabled, s.approval.as_str()],
    )?;
    Ok(())
}

pub(crate) fn insert_rule(c: &Connection, r: &AutoRule) -> Result<()> {
    c.execute(
        &format!("INSERT INTO auto_rules({RULE_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)"),
        params![
            r.id,
            r.tool,
            r.api_key_id,
            r.resource_kind.map(|k| k.as_str()),
            r.resource_id,
            r.note,
            r.enabled,
            ts_to_sql(&r.created_at),
            r.hits.min(i64::MAX as u64) as i64
        ],
    )
    .map_err(|e| super::map_constraint(e, "auto rule"))?;
    Ok(())
}

fn validate_rule(input: &AutoRuleInput) -> Result<AutoRuleInput> {
    let tool = super::non_empty(&input.tool, "tool")?;
    if input.resource_id.is_some() && input.resource_kind.is_none() {
        return Err(CoreError::InvalidInput("resource_id requires resource_kind".into()));
    }
    Ok(AutoRuleInput {
        tool,
        api_key_id: trim_opt(&input.api_key_id),
        resource_kind: input.resource_kind,
        resource_id: trim_opt(&input.resource_id),
        note: trim_opt(&input.note),
        enabled: input.enabled,
    })
}

fn get_rule_conn(c: &Connection, id: &str) -> Result<AutoRule> {
    c.query_row(&format!("SELECT {RULE_COLS} FROM auto_rules WHERE id = ?1"), [id], row_to_rule)
        .optional()?
        .ok_or_else(|| CoreError::not_found("auto rule", id))
}

impl Store {
    // ------------------------------------------------------------------ tool settings

    /// Registers catalog tools. A tool seen for the first time gets default settings
    /// (enabled, `ask`) and its default tags; afterwards the user's choices are kept.
    /// Returns the names registered now.
    pub fn ensure_tools_registered(&self, tools: &[ToolRegistration]) -> Result<Vec<String>> {
        self.with_tx(|tx| {
            let mut added = Vec::new();
            for t in tools {
                let exists: bool =
                    tx.query_row("SELECT EXISTS(SELECT 1 FROM tool_settings WHERE tool = ?1)", [&t.name], |r| {
                        r.get(0)
                    })?;
                if exists {
                    continue;
                }
                upsert_tool_settings(tx, &ToolSettings::default_for(&t.name))?;
                let mut tags = Vec::new();
                for id in &t.default_tag_ids {
                    let ok: bool =
                        tx.query_row("SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)", [id], |r| r.get(0))?;
                    if ok {
                        tags.push(id.clone());
                    }
                }
                set_target_tags(tx, TagTargetKind::Tool, &t.name, &tags)?;
                added.push(t.name.clone());
            }
            Ok(added)
        })
    }

    /// Settings of a tool (defaults if never stored).
    pub fn get_tool_settings(&self, tool: &str) -> Result<ToolSettings> {
        self.with_conn(|c| {
            Ok(c.query_row(
                "SELECT tool, enabled, approval FROM tool_settings WHERE tool = ?1",
                [tool],
                row_to_settings,
            )
            .optional()?
            .unwrap_or_else(|| ToolSettings::default_for(tool)))
        })
    }

    pub fn list_tool_settings(&self) -> Result<Vec<ToolSettings>> {
        self.with_conn(|c| {
            let mut st = c.prepare("SELECT tool, enabled, approval FROM tool_settings ORDER BY tool")?;
            Ok(st.query_map([], row_to_settings)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn set_tool_settings(&self, settings: &ToolSettings) -> Result<()> {
        self.with_conn(|c| upsert_tool_settings(c, settings))
    }

    /// Partial update; returns the resulting settings.
    pub fn update_tool_settings(&self, tool: &str, patch: &ToolSettingsPatch) -> Result<ToolSettings> {
        let mut s = self.get_tool_settings(tool)?;
        if let Some(e) = patch.enabled {
            s.enabled = e;
        }
        if let Some(a) = patch.approval {
            s.approval = a;
        }
        self.set_tool_settings(&s)?;
        Ok(s)
    }

    // ------------------------------------------------------------------ auto rules

    /// Rules, newest first.
    pub fn list_auto_rules(&self) -> Result<Vec<AutoRule>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!("SELECT {RULE_COLS} FROM auto_rules ORDER BY created_at DESC"))?;
            Ok(st.query_map([], row_to_rule)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn get_auto_rule(&self, id: &str) -> Result<AutoRule> {
        self.with_conn(|c| get_rule_conn(c, id))
    }

    pub fn create_auto_rule(&self, input: &AutoRuleInput) -> Result<AutoRule> {
        let v = validate_rule(input)?;
        let rule = AutoRule {
            id: new_id(),
            tool: v.tool,
            api_key_id: v.api_key_id,
            resource_kind: v.resource_kind,
            resource_id: v.resource_id,
            note: v.note,
            enabled: v.enabled,
            created_at: now(),
            hits: 0,
        };
        self.with_conn(|c| insert_rule(c, &rule))?;
        Ok(rule)
    }

    pub fn update_auto_rule(&self, id: &str, input: &AutoRuleInput) -> Result<AutoRule> {
        let v = validate_rule(input)?;
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE auto_rules SET tool=?2, api_key_id=?3, resource_kind=?4, resource_id=?5, note=?6, enabled=?7
                 WHERE id=?1",
                params![
                    id,
                    v.tool,
                    v.api_key_id,
                    v.resource_kind.map(|k| k.as_str()),
                    v.resource_id,
                    v.note,
                    v.enabled
                ],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("auto rule", id));
            }
            get_rule_conn(tx, id)
        })
    }

    pub fn set_auto_rule_enabled(&self, id: &str, enabled: bool) -> Result<AutoRule> {
        self.with_tx(|tx| {
            if tx.execute("UPDATE auto_rules SET enabled=?2 WHERE id=?1", params![id, enabled])? == 0 {
                return Err(CoreError::not_found("auto rule", id));
            }
            get_rule_conn(tx, id)
        })
    }

    pub fn delete_auto_rule(&self, id: &str) -> Result<()> {
        if self.with_conn(|c| Ok(c.execute("DELETE FROM auto_rules WHERE id = ?1", [id])?))? == 0 {
            return Err(CoreError::not_found("auto rule", id));
        }
        Ok(())
    }

    /// Most specific enabled rule matching a call. `None` fields of a rule are wildcards;
    /// a rule with `resource_id` only matches the same kind and id.
    pub fn find_matching_rule(
        &self,
        tool: &str,
        api_key_id: Option<&str>,
        resource_kind: Option<ResourceKind>,
        resource_id: Option<&str>,
    ) -> Result<Option<AutoRule>> {
        self.with_conn(|c| {
            Ok(c.query_row(
                &format!(
                    "SELECT {RULE_COLS} FROM auto_rules
                     WHERE enabled = 1 AND tool = ?1
                       AND (api_key_id IS NULL OR api_key_id = ?2)
                       AND (resource_kind IS NULL OR resource_kind = ?3)
                       AND (resource_id IS NULL OR resource_id = ?4)
                     ORDER BY (api_key_id IS NOT NULL) + (resource_kind IS NOT NULL) + (resource_id IS NOT NULL) DESC,
                              created_at
                     LIMIT 1"
                ),
                params![tool, api_key_id, resource_kind.map(|k| k.as_str()), resource_id],
                row_to_rule,
            )
            .optional()?)
        })
    }

    /// Increments the hit counter of a rule.
    pub fn record_rule_hit(&self, id: &str) -> Result<()> {
        self.with_conn(|c| {
            c.execute("UPDATE auto_rules SET hits = hits + 1 WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// Creates a rule "approve always actions like this one" from a queued action.
    pub fn create_rule_from_action(&self, action_id: &str, how: &RuleFromAction) -> Result<AutoRule> {
        let a = self.get_action(action_id)?;
        let (resource_kind, resource_id) = if how.same_resource && a.resource_id.is_some() {
            (a.resource_kind, a.resource_id.clone())
        } else {
            (None, None)
        };
        let note = how.note.clone().or_else(|| Some(format!("Da azione: {}", a.summary)));
        self.create_auto_rule(&AutoRuleInput {
            tool: a.tool,
            api_key_id: if how.same_key { a.api_key_id } else { None },
            resource_kind,
            resource_id,
            note,
            enabled: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{TAG_EMAIL_ID, ToolApproval};
    use crate::store::test_util::store;

    #[test]
    fn tool_settings_and_registration() {
        let s = store();
        let regs = vec![
            ToolRegistration { name: "mail_send".into(), default_tag_ids: vec![TAG_EMAIL_ID.into(), "missing".into()] },
            ToolRegistration { name: "mail_read".into(), default_tag_ids: vec![TAG_EMAIL_ID.into()] },
        ];
        assert_eq!(s.ensure_tools_registered(&regs).unwrap().len(), 2);
        assert_eq!(s.tags_for_target(TagTargetKind::Tool, "mail_send").unwrap(), vec![TAG_EMAIL_ID]);
        // user removes the tag: re-registration keeps the choice
        s.set_tags_for_target(TagTargetKind::Tool, "mail_send", &[]).unwrap();
        assert!(s.ensure_tools_registered(&regs).unwrap().is_empty());
        assert!(s.tags_for_target(TagTargetKind::Tool, "mail_send").unwrap().is_empty());

        assert_eq!(s.get_tool_settings("unknown").unwrap(), ToolSettings::default_for("unknown"));
        let t = s
            .update_tool_settings(
                "mail_send",
                &ToolSettingsPatch { enabled: None, approval: Some(ToolApproval::Block) },
            )
            .unwrap();
        assert!(t.enabled);
        assert_eq!(t.approval, ToolApproval::Block);
        assert_eq!(s.list_tool_settings().unwrap().len(), 2);
    }

    #[test]
    fn rules_matching() {
        let s = store();
        let any = s
            .create_auto_rule(&AutoRuleInput {
                tool: "files_write".into(),
                api_key_id: None,
                resource_kind: None,
                resource_id: None,
                note: None,
                enabled: true,
            })
            .unwrap();
        let specific = s
            .create_auto_rule(&AutoRuleInput {
                tool: "files_write".into(),
                api_key_id: Some("k1".into()),
                resource_kind: Some(ResourceKind::Folder),
                resource_id: Some("f1".into()),
                note: Some("x".into()),
                enabled: true,
            })
            .unwrap();
        let m = |k: Option<&str>, r: Option<&str>| {
            s.find_matching_rule("files_write", k, r.map(|_| ResourceKind::Folder), r).unwrap().map(|r| r.id)
        };
        assert_eq!(m(Some("k1"), Some("f1")), Some(specific.id.clone()));
        assert_eq!(m(Some("k2"), Some("f1")), Some(any.id.clone()));
        assert_eq!(m(None, None), Some(any.id.clone()));
        assert!(s.find_matching_rule("files_delete", None, None, None).unwrap().is_none());

        s.set_auto_rule_enabled(&any.id, false).unwrap();
        assert_eq!(m(Some("k2"), Some("f1")), None);
        assert_eq!(
            s.find_matching_rule("files_write", Some("k1"), Some(ResourceKind::MailAccount), Some("f1")).unwrap(),
            None,
            "resource kind must match"
        );

        s.record_rule_hit(&specific.id).unwrap();
        s.record_rule_hit(&specific.id).unwrap();
        assert_eq!(s.get_auto_rule(&specific.id).unwrap().hits, 2);

        let mut upd = AutoRuleInput {
            tool: "files_mkdir".into(),
            api_key_id: None,
            resource_kind: None,
            resource_id: Some("f1".into()),
            note: None,
            enabled: true,
        };
        assert!(s.update_auto_rule(&specific.id, &upd).is_err(), "resource_id without kind");
        upd.resource_id = None;
        assert_eq!(s.update_auto_rule(&specific.id, &upd).unwrap().tool, "files_mkdir");
        s.delete_auto_rule(&specific.id).unwrap();
        assert_eq!(s.list_auto_rules().unwrap().len(), 1);
    }
}
