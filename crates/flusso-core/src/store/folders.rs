//! Folder categories and folders.

use rusqlite::{Connection, OptionalExtension, Row, params};

use super::mail::delete_resource_rules;
use super::tags::{delete_target_tags, load_tag_map, load_target_tags, set_target_tags};
use super::{Store, col_enum, col_ts, map_constraint, non_empty};
use crate::error::{CoreError, Result};
use crate::models::{
    Category, CategoryInput, Folder, FolderConfig, FolderInput, FolderProvider, ResourceKind, TagTargetKind,
};
use crate::util::{new_id, now, ts_to_sql};

const CAT_COLS: &str = "id, name, icon, color, sort";
const FOLDER_COLS: &str =
    "id, category_id, name, provider, config, access, enabled, secret_ref, created_at, updated_at";

fn row_to_category(r: &Row<'_>) -> rusqlite::Result<Category> {
    Ok(Category {
        id: r.get("id")?,
        name: r.get("name")?,
        icon: r.get("icon")?,
        color: r.get("color")?,
        sort: r.get("sort")?,
    })
}

fn row_to_folder(r: &Row<'_>) -> rusqlite::Result<Folder> {
    let provider: FolderProvider = col_enum(r, "provider")?;
    let config: serde_json::Value = super::col_json(r, "config")?;
    let config = FolderConfig::from_parts(provider, config)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(e)))?;
    Ok(Folder {
        id: r.get("id")?,
        category_id: r.get("category_id")?,
        name: r.get("name")?,
        config,
        access: col_enum(r, "access")?,
        enabled: r.get("enabled")?,
        secret_ref: r.get("secret_ref")?,
        created_at: col_ts(r, "created_at")?,
        updated_at: col_ts(r, "updated_at")?,
        tag_ids: Vec::new(),
    })
}

fn validate_category(input: &CategoryInput) -> Result<CategoryInput> {
    Ok(CategoryInput {
        name: non_empty(&input.name, "category name")?,
        icon: non_empty(&input.icon, "category icon")?,
        color: non_empty(&input.color, "category color")?,
    })
}

fn validate_config(config: &FolderConfig) -> Result<FolderConfig> {
    Ok(match config {
        FolderConfig::Local(c) => {
            let path = non_empty(&c.path, "path")?;
            if !std::path::Path::new(&path).is_absolute() {
                return Err(CoreError::InvalidInput("local folder path must be absolute".into()));
            }
            FolderConfig::Local(crate::models::LocalConfig { path })
        }
        FolderConfig::Webdav(c) => {
            let base_url = non_empty(&c.base_url, "server URL")?;
            if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
                return Err(CoreError::InvalidInput("server URL must start with https:// or http://".into()));
            }
            let root = c.root_path.trim();
            FolderConfig::Webdav(crate::models::WebdavConfig {
                base_url,
                username: non_empty(&c.username, "username")?,
                root_path: if root.is_empty() { "/".into() } else { root.to_owned() },
            })
        }
        FolderConfig::Gdrive(c) => {
            let root = c.root_folder_id.trim();
            FolderConfig::Gdrive(crate::models::GdriveConfig {
                client_id: non_empty(&c.client_id, "client id")?,
                root_folder_id: if root.is_empty() { "root".into() } else { root.to_owned() },
                account_email: super::trim_opt(&c.account_email),
            })
        }
    })
}

pub(crate) fn insert_category(c: &Connection, cat: &Category) -> Result<()> {
    c.execute(
        &format!("INSERT INTO categories({CAT_COLS}) VALUES (?1, ?2, ?3, ?4, ?5)"),
        params![cat.id, cat.name, cat.icon, cat.color, cat.sort],
    )
    .map_err(|e| map_constraint(e, &format!("a category named '{}'", cat.name)))?;
    Ok(())
}

pub(crate) fn insert_folder(c: &Connection, f: &Folder) -> Result<()> {
    c.execute(
        &format!("INSERT INTO folders({FOLDER_COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)"),
        params![
            f.id,
            f.category_id,
            f.name,
            f.provider().as_str(),
            f.config.config_json().to_string(),
            f.access.as_str(),
            f.enabled,
            f.secret_ref,
            ts_to_sql(&f.created_at),
            ts_to_sql(&f.updated_at)
        ],
    )
    .map_err(|e| map_constraint(e, "folder"))?;
    Ok(())
}

pub(crate) fn get_folder_conn(c: &Connection, id: &str) -> Result<Folder> {
    let mut f = c
        .query_row(&format!("SELECT {FOLDER_COLS} FROM folders WHERE id = ?1"), [id], row_to_folder)
        .optional()?
        .ok_or_else(|| CoreError::not_found("folder", id))?;
    f.tag_ids = load_target_tags(c, TagTargetKind::Folder, id)?;
    Ok(f)
}

fn ensure_category(c: &Connection, id: &str) -> Result<()> {
    let exists: bool = c.query_row("SELECT EXISTS(SELECT 1 FROM categories WHERE id = ?1)", [id], |r| r.get(0))?;
    if exists { Ok(()) } else { Err(CoreError::InvalidInput(format!("unknown category {id}"))) }
}

impl Store {
    // ------------------------------------------------------------------ categories

    /// Categories in display order.
    pub fn list_categories(&self) -> Result<Vec<Category>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!("SELECT {CAT_COLS} FROM categories ORDER BY sort, name COLLATE NOCASE"))?;
            Ok(st.query_map([], row_to_category)?.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    pub fn get_category(&self, id: &str) -> Result<Category> {
        self.with_conn(|c| {
            c.query_row(&format!("SELECT {CAT_COLS} FROM categories WHERE id = ?1"), [id], row_to_category)
                .optional()?
                .ok_or_else(|| CoreError::not_found("category", id))
        })
    }

    /// Creates a category at the end of the list.
    pub fn create_category(&self, input: &CategoryInput) -> Result<Category> {
        let v = validate_category(input)?;
        self.with_tx(|tx| {
            let sort: i64 = tx.query_row("SELECT COALESCE(MAX(sort), -1) + 1 FROM categories", [], |r| r.get(0))?;
            let cat = Category { id: new_id(), name: v.name, icon: v.icon, color: v.color, sort };
            insert_category(tx, &cat)?;
            Ok(cat)
        })
    }

    pub fn update_category(&self, id: &str, input: &CategoryInput) -> Result<Category> {
        let v = validate_category(input)?;
        let n = self.with_conn(|c| {
            c.execute(
                "UPDATE categories SET name=?2, icon=?3, color=?4 WHERE id=?1",
                params![id, v.name, v.icon, v.color],
            )
            .map_err(|e| map_constraint(e, &format!("a category named '{}'", v.name)))
        })?;
        if n == 0 {
            return Err(CoreError::not_found("category", id));
        }
        self.get_category(id)
    }

    /// Deletes an empty category (`Conflict` if it still contains folders).
    pub fn delete_category(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            let folders: i64 =
                tx.query_row("SELECT COUNT(*) FROM folders WHERE category_id = ?1", [id], |r| r.get(0))?;
            if folders > 0 {
                return Err(CoreError::Conflict(format!("the category still contains {folders} folder(s)")));
            }
            if tx.execute("DELETE FROM categories WHERE id = ?1", [id])? == 0 {
                return Err(CoreError::not_found("category", id));
            }
            Ok(())
        })
    }

    /// Sets the order: `ids[0]` first. Ids not listed keep their relative order after them.
    pub fn reorder_categories(&self, ids: &[String]) -> Result<Vec<Category>> {
        self.with_tx(|tx| {
            reorder(tx, "categories", ids)?;
            Ok(())
        })?;
        self.list_categories()
    }

    // ------------------------------------------------------------------ folders

    /// All folders ordered by category order then name.
    pub fn list_folders(&self) -> Result<Vec<Folder>> {
        self.with_conn(|c| {
            let tags = load_tag_map(c, TagTargetKind::Folder)?;
            let mut st = c.prepare(&format!(
                "SELECT {} FROM folders f JOIN categories c ON c.id = f.category_id
                 ORDER BY c.sort, f.name COLLATE NOCASE",
                FOLDER_COLS.split(", ").map(|col| format!("f.{col} AS {col}")).collect::<Vec<_>>().join(", ")
            ))?;
            let mut out = st.query_map([], row_to_folder)?.collect::<rusqlite::Result<Vec<_>>>()?;
            for f in &mut out {
                f.tag_ids = tags.get(&f.id).cloned().unwrap_or_default();
            }
            Ok(out)
        })
    }

    pub fn get_folder(&self, id: &str) -> Result<Folder> {
        self.with_conn(|c| get_folder_conn(c, id))
    }

    /// Finds a folder by id, or by name (case-insensitive) when no id matches. Tools accept both.
    pub fn find_folder(&self, id_or_name: &str) -> Result<Option<Folder>> {
        self.with_conn(|c| {
            let id: Option<String> = c
                .query_row(
                    "SELECT id FROM folders WHERE id = ?1
                     UNION ALL SELECT id FROM folders WHERE name = ?1 COLLATE NOCASE LIMIT 1",
                    [id_or_name.trim()],
                    |r| r.get(0),
                )
                .optional()?;
            id.map(|id| get_folder_conn(c, &id)).transpose()
        })
    }

    /// Creates a folder (credential, if any, goes to the vault + [`Store::set_folder_secret_ref`]).
    pub fn create_folder(&self, input: &FolderInput) -> Result<Folder> {
        let config = validate_config(&input.config)?;
        let name = non_empty(&input.name, "folder name")?;
        let ts = now();
        let f = Folder {
            id: new_id(),
            category_id: input.category_id.clone(),
            name,
            config,
            access: input.access,
            enabled: input.enabled,
            secret_ref: None,
            created_at: ts,
            updated_at: ts,
            tag_ids: Vec::new(),
        };
        self.with_tx(|tx| {
            ensure_category(tx, &f.category_id)?;
            insert_folder(tx, &f)?;
            if let Some(tags) = &input.tag_ids {
                set_target_tags(tx, TagTargetKind::Folder, &f.id, tags)?;
            }
            get_folder_conn(tx, &f.id)
        })
    }

    /// Full update. Changing the provider is allowed (the caller should then replace the secret).
    pub fn update_folder(&self, id: &str, input: &FolderInput) -> Result<Folder> {
        let config = validate_config(&input.config)?;
        let name = non_empty(&input.name, "folder name")?;
        self.with_tx(|tx| {
            ensure_category(tx, &input.category_id)?;
            let n = tx.execute(
                "UPDATE folders SET category_id=?2, name=?3, provider=?4, config=?5, access=?6, enabled=?7,
                 updated_at=?8 WHERE id=?1",
                params![
                    id,
                    input.category_id,
                    name,
                    config.provider().as_str(),
                    config.config_json().to_string(),
                    input.access.as_str(),
                    input.enabled,
                    ts_to_sql(&now())
                ],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("folder", id));
            }
            if let Some(tags) = &input.tag_ids {
                set_target_tags(tx, TagTargetKind::Folder, id, tags)?;
            }
            get_folder_conn(tx, id)
        })
    }

    pub fn set_folder_enabled(&self, id: &str, enabled: bool) -> Result<Folder> {
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE folders SET enabled=?2, updated_at=?3 WHERE id=?1",
                params![id, enabled, ts_to_sql(&now())],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("folder", id));
            }
            get_folder_conn(tx, id)
        })
    }

    /// Updates provider config only (e.g. `account_email` after Google OAuth).
    pub fn set_folder_config(&self, id: &str, config: &FolderConfig) -> Result<Folder> {
        let config = validate_config(config)?;
        self.with_tx(|tx| {
            let n = tx.execute(
                "UPDATE folders SET provider=?2, config=?3, updated_at=?4 WHERE id=?1",
                params![id, config.provider().as_str(), config.config_json().to_string(), ts_to_sql(&now())],
            )?;
            if n == 0 {
                return Err(CoreError::not_found("folder", id));
            }
            get_folder_conn(tx, id)
        })
    }

    pub fn set_folder_secret_ref(&self, id: &str, secret_ref: Option<&str>) -> Result<()> {
        let n = self.with_conn(|c| {
            Ok(c.execute(
                "UPDATE folders SET secret_ref=?2, updated_at=?3 WHERE id=?1",
                params![id, secret_ref, ts_to_sql(&now())],
            )?)
        })?;
        if n == 0 {
            return Err(CoreError::not_found("folder", id));
        }
        Ok(())
    }

    /// Deletes the folder, its tags, its secret and the auto rules scoped to it.
    pub fn delete_folder(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            let f = get_folder_conn(tx, id)?;
            tx.execute("DELETE FROM folders WHERE id = ?1", [id])?;
            delete_target_tags(tx, TagTargetKind::Folder, id)?;
            delete_resource_rules(tx, ResourceKind::Folder, id)?;
            if let Some(r) = f.secret_ref {
                tx.execute("DELETE FROM secrets WHERE ref = ?1", [r])?;
            }
            Ok(())
        })
    }
}

/// Rewrites the `sort` column of `table` so that `ids` come first in that order.
pub(crate) fn reorder(c: &Connection, table: &str, ids: &[String]) -> Result<()> {
    let mut st = c.prepare(&format!("SELECT id FROM {table} ORDER BY sort, rowid"))?;
    let existing = st.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    for id in ids {
        if !existing.contains(id) {
            return Err(CoreError::not_found("item", id.clone()));
        }
    }
    let rest = existing.iter().filter(|id| !ids.contains(id));
    for (i, id) in ids.iter().chain(rest).enumerate() {
        c.execute(&format!("UPDATE {table} SET sort = ?2 WHERE id = ?1"), params![id, i as i64])?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::models::{
        CATEGORY_ARCHIVE_ID, CATEGORY_DOCUMENTS_ID, FolderAccess, GdriveConfig, LocalConfig, TAG_FILE_ID, WebdavConfig,
    };
    use crate::store::test_util::store;

    pub fn local_input(name: &str, path: &str) -> FolderInput {
        FolderInput {
            category_id: CATEGORY_DOCUMENTS_ID.into(),
            name: name.into(),
            config: FolderConfig::Local(LocalConfig { path: path.into() }),
            access: FolderAccess::ReadWrite,
            enabled: true,
            tag_ids: Some(vec![TAG_FILE_ID.into()]),
        }
    }

    fn abs_path() -> String {
        std::env::temp_dir().to_string_lossy().into_owned()
    }

    #[test]
    fn categories() {
        let s = store();
        let c = s
            .create_category(&CategoryInput { name: "Clienti".into(), icon: "users".into(), color: "#f00".into() })
            .unwrap();
        assert_eq!(c.sort, 3);
        assert!(matches!(
            s.create_category(&CategoryInput { name: "clienti".into(), icon: "x".into(), color: "#f00".into() }),
            Err(CoreError::Conflict(_))
        ));
        let list = s.reorder_categories(&[c.id.clone(), CATEGORY_ARCHIVE_ID.into()]).unwrap();
        assert_eq!(list[0].id, c.id);
        assert_eq!(list[1].id, CATEGORY_ARCHIVE_ID);
        assert_eq!(list.len(), 4);
        let u = s
            .update_category(&c.id, &CategoryInput { name: "Clienti 2".into(), icon: "u".into(), color: "#0f0".into() })
            .unwrap();
        assert_eq!(u.name, "Clienti 2");
        assert!(s.reorder_categories(&["nope".into()]).is_err());
    }

    #[test]
    fn folders_crud() {
        let s = store();
        let f = s.create_folder(&local_input("Docs", &abs_path())).unwrap();
        assert_eq!(f.provider(), FolderProvider::Local);
        assert_eq!(f.tag_ids, vec![TAG_FILE_ID]);
        assert_eq!(s.get_folder(&f.id).unwrap(), f);
        assert_eq!(s.find_folder("docs").unwrap().unwrap().id, f.id);
        assert_eq!(s.find_folder(&f.id).unwrap().unwrap().id, f.id);
        assert!(s.find_folder("zzz").unwrap().is_none());
        assert!(s.create_folder(&local_input("Rel", "relative/path")).is_err());

        let mut inp = local_input("Cloud", "");
        inp.config = FolderConfig::Webdav(WebdavConfig {
            base_url: "https://cloud.example.com/remote.php/dav/files/mario".into(),
            username: "mario".into(),
            root_path: "".into(),
        });
        inp.access = FolderAccess::Read;
        let w = s.update_folder(&f.id, &inp).unwrap();
        assert_eq!(w.provider(), FolderProvider::Webdav);
        assert!(!w.is_writable());
        match &w.config {
            FolderConfig::Webdav(c) => assert_eq!(c.root_path, "/"),
            other => panic!("unexpected {other:?}"),
        }
        let g = s
            .set_folder_config(
                &f.id,
                &FolderConfig::Gdrive(GdriveConfig {
                    client_id: "cid".into(),
                    root_folder_id: "".into(),
                    account_email: Some("a@b.c".into()),
                }),
            )
            .unwrap();
        assert_eq!(g.provider(), FolderProvider::Gdrive);

        assert!(matches!(s.delete_category(CATEGORY_DOCUMENTS_ID), Err(CoreError::Conflict(_))));
        let mut bad = local_input("X", &abs_path());
        bad.category_id = "nope".into();
        assert!(matches!(s.create_folder(&bad), Err(CoreError::InvalidInput(_))));

        s.set_folder_secret_ref(&f.id, Some("folder:x")).unwrap();
        assert!(!s.set_folder_enabled(&f.id, false).unwrap().enabled);
        assert_eq!(s.list_folders().unwrap().len(), 1);
        s.delete_folder(&f.id).unwrap();
        assert!(s.list_folders().unwrap().is_empty());
        s.delete_category(CATEGORY_DOCUMENTS_ID).unwrap();
    }
}
