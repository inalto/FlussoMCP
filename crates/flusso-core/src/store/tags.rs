//! Tags and taggings.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{Store, map_constraint, non_empty, trim_opt};
use crate::error::{CoreError, Result};
use crate::models::{Tag, TagInput, TagTargetKind, TagUsage, TagWithUsage, Tagging};
use crate::util::new_id;

const TAG_COLS: &str = "id, name, color, description, builtin";

fn row_to_tag(r: &Row<'_>) -> rusqlite::Result<Tag> {
    Ok(Tag {
        id: r.get("id")?,
        name: r.get("name")?,
        color: r.get("color")?,
        description: r.get("description")?,
        builtin: r.get("builtin")?,
    })
}

fn validate_input(input: &TagInput) -> Result<(String, String)> {
    let name = non_empty(&input.name, "tag name")?;
    // Names are used in `?tags=a,b` filters: no commas or whitespace inside.
    if name.contains(',') || name.chars().any(char::is_whitespace) {
        return Err(CoreError::InvalidInput("tag name must not contain spaces or commas".into()));
    }
    if name.chars().count() > 40 {
        return Err(CoreError::InvalidInput("tag name is too long (max 40)".into()));
    }
    let color = non_empty(&input.color, "tag color")?;
    Ok((name, color))
}

/// Tag ids of a target, sorted by tag name.
pub(crate) fn load_target_tags(c: &Connection, kind: TagTargetKind, target_id: &str) -> Result<Vec<String>> {
    let mut st = c.prepare_cached(
        "SELECT t.tag_id FROM taggings t JOIN tags g ON g.id = t.tag_id
         WHERE t.target_kind = ?1 AND t.target_id = ?2 ORDER BY g.name COLLATE NOCASE",
    )?;
    let ids =
        st.query_map(params![kind.as_str(), target_id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(ids)
}

/// `target_id -> tag ids` for every target of a kind.
pub(crate) fn load_tag_map(c: &Connection, kind: TagTargetKind) -> Result<HashMap<String, Vec<String>>> {
    let mut st = c.prepare_cached(
        "SELECT t.target_id, t.tag_id FROM taggings t JOIN tags g ON g.id = t.tag_id
         WHERE t.target_kind = ?1 ORDER BY g.name COLLATE NOCASE",
    )?;
    let mut map: HashMap<String, Vec<String>> = HashMap::new();
    let rows = st.query_map([kind.as_str()], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (target, tag) = row?;
        map.entry(target).or_default().push(tag);
    }
    Ok(map)
}

/// Replaces the tags of a target. Unknown tag ids are an error.
pub(crate) fn set_target_tags(c: &Connection, kind: TagTargetKind, target_id: &str, tag_ids: &[String]) -> Result<()> {
    for id in tag_ids {
        let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM tags WHERE id = ?1)", [id], |r| r.get(0))?;
        if !exists {
            return Err(CoreError::InvalidInput(format!("unknown tag id {id}")));
        }
    }
    c.execute("DELETE FROM taggings WHERE target_kind = ?1 AND target_id = ?2", params![kind.as_str(), target_id])?;
    for id in tag_ids {
        c.execute(
            "INSERT OR IGNORE INTO taggings(tag_id, target_kind, target_id) VALUES (?1, ?2, ?3)",
            params![id, kind.as_str(), target_id],
        )?;
    }
    Ok(())
}

pub(crate) fn delete_target_tags(c: &Connection, kind: TagTargetKind, target_id: &str) -> Result<()> {
    c.execute("DELETE FROM taggings WHERE target_kind = ?1 AND target_id = ?2", params![kind.as_str(), target_id])?;
    Ok(())
}

impl Store {
    /// All tags by name.
    pub fn list_tags(&self) -> Result<Vec<Tag>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!("SELECT {TAG_COLS} FROM tags ORDER BY name COLLATE NOCASE"))?;
            Ok(st.query_map([], row_to_tag)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// All tags with usage counts (Tags screen).
    pub fn list_tags_with_usage(&self) -> Result<Vec<TagWithUsage>> {
        let tags = self.list_tags()?;
        self.with_conn(|c| {
            let mut usage: HashMap<String, TagUsage> = HashMap::new();
            let mut st =
                c.prepare("SELECT tag_id, target_kind, COUNT(*) FROM taggings GROUP BY tag_id, target_kind")?;
            let rows =
                st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, u32>(2)?)))?;
            for row in rows {
                let (tag, kind, n) = row?;
                let u = usage.entry(tag).or_default();
                match kind.as_str() {
                    "tool" => u.tools += n,
                    "mail_account" => u.mail_accounts += n,
                    "folder" => u.folders += n,
                    "guideline" => u.guidelines += n,
                    "telegram_chat" => u.telegram_chats += n,
                    _ => {}
                }
                u.total += n;
            }
            Ok(tags
                .into_iter()
                .map(|tag| {
                    let usage = usage.remove(&tag.id).unwrap_or_default();
                    TagWithUsage { tag, usage }
                })
                .collect())
        })
    }

    pub fn get_tag(&self, id: &str) -> Result<Tag> {
        self.with_conn(|c| {
            c.query_row(&format!("SELECT {TAG_COLS} FROM tags WHERE id = ?1"), [id], row_to_tag)
                .optional()?
                .ok_or_else(|| CoreError::not_found("tag", id))
        })
    }

    /// Case-insensitive lookup by name.
    pub fn find_tag_by_name(&self, name: &str) -> Result<Option<Tag>> {
        self.with_conn(|c| {
            Ok(c.query_row(&format!("SELECT {TAG_COLS} FROM tags WHERE name = ?1"), [name.trim()], row_to_tag)
                .optional()?)
        })
    }

    pub fn create_tag(&self, input: &TagInput) -> Result<Tag> {
        let (name, color) = validate_input(input)?;
        let tag = Tag { id: new_id(), name, color, description: trim_opt(&input.description), builtin: false };
        self.with_conn(|c| {
            c.execute(
                "INSERT INTO tags(id, name, color, description, builtin) VALUES (?1, ?2, ?3, ?4, 0)",
                params![tag.id, tag.name, tag.color, tag.description],
            )
            .map_err(|e| map_constraint(e, &format!("a tag named '{}'", tag.name)))?;
            Ok(())
        })?;
        Ok(tag)
    }

    /// Rename / recolor. Builtin tags can be edited too (their id is stable).
    pub fn update_tag(&self, id: &str, input: &TagInput) -> Result<Tag> {
        let (name, color) = validate_input(input)?;
        let desc = trim_opt(&input.description);
        let n = self.with_conn(|c| {
            c.execute(
                "UPDATE tags SET name = ?2, color = ?3, description = ?4 WHERE id = ?1",
                params![id, name, color, desc],
            )
            .map_err(|e| map_constraint(e, &format!("a tag named '{name}'")))
        })?;
        if n == 0 {
            return Err(CoreError::not_found("tag", id));
        }
        self.get_tag(id)
    }

    /// Deletes a tag and its taggings. Builtin tags cannot be deleted.
    pub fn delete_tag(&self, id: &str) -> Result<()> {
        if self.get_tag(id)?.builtin {
            return Err(CoreError::Conflict("builtin tags cannot be deleted".into()));
        }
        self.with_conn(|c| {
            c.execute("DELETE FROM tags WHERE id = ?1", [id])?;
            Ok(())
        })
    }

    /// Replaces the tags of a target; returns the stored tag ids.
    pub fn set_tags_for_target(&self, kind: TagTargetKind, target_id: &str, tag_ids: &[String]) -> Result<Vec<String>> {
        self.with_tx(|tx| {
            set_target_tags(tx, kind, target_id, tag_ids)?;
            load_target_tags(tx, kind, target_id)
        })
    }

    pub fn tags_for_target(&self, kind: TagTargetKind, target_id: &str) -> Result<Vec<String>> {
        self.with_conn(|c| load_target_tags(c, kind, target_id))
    }

    /// `target_id -> tag ids` for all targets of a kind (e.g. every tool).
    pub fn tag_map(&self, kind: TagTargetKind) -> Result<HashMap<String, Vec<String>>> {
        self.with_conn(|c| load_tag_map(c, kind))
    }

    /// Targets of a kind carrying a tag.
    pub fn targets_with_tag(&self, kind: TagTargetKind, tag_id: &str) -> Result<Vec<String>> {
        self.with_conn(|c| {
            let mut st =
                c.prepare("SELECT target_id FROM taggings WHERE target_kind = ?1 AND tag_id = ?2 ORDER BY target_id")?;
            Ok(st
                .query_map(params![kind.as_str(), tag_id], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?)
        })
    }

    /// Every tagging row.
    pub fn list_taggings(&self) -> Result<Vec<Tagging>> {
        self.with_conn(|c| {
            let mut st =
                c.prepare("SELECT tag_id, target_kind, target_id FROM taggings ORDER BY target_kind, target_id")?;
            Ok(st
                .query_map([], |r| {
                    Ok(Tagging {
                        tag_id: r.get(0)?,
                        target_kind: super::col_enum(r, "target_kind")?,
                        target_id: r.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Resolves tag names (case-insensitive) to ids; unknown names are ignored.
    pub fn tag_ids_by_names(&self, names: &[String]) -> Result<Vec<String>> {
        let mut out = Vec::new();
        for n in names {
            if let Some(t) = self.find_tag_by_name(n)? {
                out.push(t.id);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::TAG_EMAIL_ID;
    use crate::store::test_util::store;

    fn input(name: &str) -> TagInput {
        TagInput { name: name.into(), color: "#123456".into(), description: Some("  ".into()) }
    }

    #[test]
    fn crud_and_usage() {
        let s = store();
        let t = s.create_tag(&input("lavoro")).unwrap();
        assert_eq!(t.description, None);
        assert!(matches!(s.create_tag(&input("LAVORO")), Err(CoreError::Conflict(_))));
        assert!(matches!(s.create_tag(&input("a b")), Err(CoreError::InvalidInput(_))));
        let t2 = s.update_tag(&t.id, &input("ufficio")).unwrap();
        assert_eq!(t2.name, "ufficio");
        assert_eq!(s.find_tag_by_name("UFFICIO").unwrap().unwrap().id, t.id);

        s.set_tags_for_target(TagTargetKind::Tool, "mail_send", &[t.id.clone(), TAG_EMAIL_ID.into()]).unwrap();
        s.set_tags_for_target(TagTargetKind::Folder, "f1", std::slice::from_ref(&t.id)).unwrap();
        let tags = s.tags_for_target(TagTargetKind::Tool, "mail_send").unwrap();
        assert_eq!(tags.len(), 2);
        assert!(s.set_tags_for_target(TagTargetKind::Tool, "x", &["nope".into()]).is_err());

        let usage = s.list_tags_with_usage().unwrap();
        let u = usage.iter().find(|u| u.tag.id == t.id).unwrap();
        assert_eq!((u.usage.tools, u.usage.folders, u.usage.total), (1, 1, 2));
        assert_eq!(s.targets_with_tag(TagTargetKind::Tool, &t.id).unwrap(), vec!["mail_send"]);
        assert_eq!(s.tag_map(TagTargetKind::Tool).unwrap()["mail_send"].len(), 2);
        assert_eq!(s.tag_ids_by_names(&["email".into(), "zzz".into()]).unwrap(), vec![TAG_EMAIL_ID]);

        s.delete_tag(&t.id).unwrap();
        assert_eq!(s.tags_for_target(TagTargetKind::Tool, "mail_send").unwrap(), vec![TAG_EMAIL_ID]);
        assert!(matches!(s.delete_tag(TAG_EMAIL_ID), Err(CoreError::Conflict(_))));
        assert!(matches!(s.get_tag("nope"), Err(CoreError::NotFound { .. })));
        assert_eq!(s.list_taggings().unwrap().len(), 1);
    }
}
