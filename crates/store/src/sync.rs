//! Cloud sync data: the whole library as one document keyed by stable uids, merged per item
//! (the most recent edit wins, deletions travel as tombstones).

use super::{creates_loop, Store, NOW};
use rusqlite::{params, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Edit time of the untouched examples seeded on first run: anything synced is newer.
pub const EPOCH: &str = "1970-01-01 00:00:00.000";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Default)]
#[serde(default)]
pub struct Library {
    pub folders: Vec<SyncFolder>,
    pub snippets: Vec<SyncSnippet>,
    pub tombstones: Vec<Tombstone>,
    /// The user's preferences (absent until changed once on some PC); newest wins as a whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<SyncSettings>,
}

/// Settings that follow the user to every PC. Machine-specific ones (autostart, run as admin) stay local.
pub const SYNCED_SETTINGS: &[&str] =
    &["lang", "popup_hotkey", "clip_hotkey", "clip_history", "fix_double_caps", "capitalize_sentences", "popup_sort", "share_with", "excluded_apps", "theme"];
/// Local setting holding when the synced settings were last changed (the sync clock).
pub const SETTINGS_STAMP: &str = "settings_updated_at";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SyncSettings {
    pub values: BTreeMap<String, String>,
    pub updated_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SyncFolder {
    pub uid: String,
    pub parent: Option<String>,
    pub name: String,
    #[serde(default)] // documents written before folder shortcuts
    pub hotkey: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] // documents written before folder colours
    pub color: Option<String>,
    pub updated_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SyncSnippet {
    pub uid: String,
    pub folder: Option<String>,
    pub name: String,
    pub trigger: Option<String>,
    pub body: String,
    pub immediate: bool,
    pub case_sensitive: bool,
    pub enabled: bool,
    pub hotkey: Option<String>,
    #[serde(default)] // documents written before manual order
    pub position: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] // documents written before phrase colours
    pub color: Option<String>,
    /// Always empty: tags are gone, kept so older versions can still read the document.
    #[serde(default)]
    pub tags: Vec<String>,
    pub updated_at: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Tombstone {
    pub uid: String,
    pub deleted_at: String,
}

trait Stamped {
    fn uid(&self) -> &str;
    fn stamp(&self) -> &str;
}
impl Stamped for SyncFolder {
    fn uid(&self) -> &str {
        &self.uid
    }
    fn stamp(&self) -> &str {
        &self.updated_at
    }
}
impl Stamped for SyncSnippet {
    fn uid(&self) -> &str {
        &self.uid
    }
    fn stamp(&self) -> &str {
        &self.updated_at
    }
}

impl Library {
    /// Only the examples seeded on first run, never edited: a new PC drops them for the synced library.
    /// The same folders and phrases, whenever they were changed.
    pub fn same_content(&self, other: &Self) -> bool {
        let plain = |l: &Self| {
            let (mut folders, mut snippets) = (l.folders.clone(), l.snippets.clone());
            folders.iter_mut().for_each(|f| f.updated_at.clear());
            snippets.iter_mut().for_each(|s| s.updated_at.clear());
            (folders, snippets)
        };
        plain(self) == plain(other)
    }

    pub fn is_pristine(&self) -> bool {
        self.folders.iter().all(|f| f.updated_at == EPOCH) && self.snippets.iter().all(|s| s.updated_at == EPOCH)
    }
}

/// Per item, the newest version wins; a deletion newer than every version removes the item.
/// Output is sorted by uid, so equal libraries compare equal. Ties keep `a`.
/// ponytail: tombstones are never pruned (~70 bytes each); prune old ones if the file ever gets big.
pub fn merge(a: &Library, b: &Library) -> Library {
    let mut tombs: BTreeMap<String, String> = BTreeMap::new();
    for t in a.tombstones.iter().chain(&b.tombstones) {
        let d = tombs.entry(t.uid.clone()).or_default();
        if t.deleted_at > *d {
            d.clone_from(&t.deleted_at);
        }
    }
    let folders = newest(&a.folders, &b.folders, &mut tombs);
    let snippets = newest(&a.snippets, &b.snippets, &mut tombs);
    let tombstones = tombs.into_iter().map(|(uid, deleted_at)| Tombstone { uid, deleted_at }).collect();
    let settings = match (&a.settings, &b.settings) {
        (Some(x), Some(y)) if y.updated_at > x.updated_at => Some(y.clone()),
        (x, y) => x.clone().or_else(|| y.clone()),
    };
    Library { folders, snippets, tombstones, settings }
}

fn newest<T: Stamped + Clone>(a: &[T], b: &[T], tombs: &mut BTreeMap<String, String>) -> Vec<T> {
    let mut best: BTreeMap<&str, &T> = BTreeMap::new();
    for x in a.iter().chain(b) {
        match best.get(x.uid()) {
            Some(y) if y.stamp() >= x.stamp() => {}
            _ => {
                best.insert(x.uid(), x);
            }
        }
    }
    let mut out = Vec::new();
    for x in best.into_values() {
        match tombs.get(x.uid()) {
            Some(d) if d.as_str() > x.stamp() => {}
            found => {
                if found.is_some() {
                    tombs.remove(x.uid()); // edited after the deletion: it lives on
                }
                out.push(x.clone());
            }
        }
    }
    out
}

impl Store {
    /// The library as the sync document (local ids replaced by uids).
    pub fn sync_snapshot(&self) -> Result<Library> {
        let mut st = self.db.prepare(
            "SELECT f.uid, p.uid, f.name, f.updated_at, f.hotkey, f.color FROM folder f LEFT JOIN folder p ON p.id = f.parent_id
             WHERE f.shared IS NULL ORDER BY f.uid",
        )?;
        let folders = st
            .query_map([], |r| Ok(SyncFolder { uid: r.get(0)?, parent: r.get(1)?, name: r.get(2)?, updated_at: r.get(3)?, hotkey: r.get(4)?, color: r.get(5)? }))?
            .collect::<Result<_>>()?;
        let mut st = self.db.prepare(
            "SELECT s.uid, f.uid, s.name, s.trigger, s.body, s.mode, s.case_sensitive, s.enabled, s.hotkey, s.updated_at, s.position, s.color
             FROM snippet s LEFT JOIN folder f ON f.id = s.folder_id WHERE s.shared IS NULL ORDER BY s.uid",
        )?;
        let snippets: Vec<SyncSnippet> = st
            .query_map([], |r| {
                Ok(SyncSnippet {
                    uid: r.get(0)?,
                    folder: r.get(1)?,
                    name: r.get(2)?,
                    trigger: r.get(3)?,
                    body: r.get(4)?,
                    immediate: r.get::<_, String>(5)? == "immediate",
                    case_sensitive: r.get(6)?,
                    enabled: r.get(7)?,
                    hotkey: r.get(8)?,
                    position: r.get(10)?,
                    color: r.get(11)?,
                    tags: vec![],
                    updated_at: r.get(9)?,
                })
            })?
            .collect::<Result<_>>()?;

        let mut st = self.db.prepare("SELECT uid, deleted_at FROM tombstone ORDER BY uid")?;
        let tombstones =
            st.query_map([], |r| Ok(Tombstone { uid: r.get(0)?, deleted_at: r.get(1)? }))?.collect::<Result<_>>()?;
        let settings = match self.setting(SETTINGS_STAMP)? {
            Some(updated_at) if !updated_at.is_empty() => {
                let mut values = BTreeMap::new();
                for k in SYNCED_SETTINGS {
                    if let Some(v) = self.setting(k)? {
                        values.insert(k.to_string(), v);
                    }
                }
                Some(SyncSettings { values, updated_at })
            }
            _ => None,
        };
        Ok(Library { folders, snippets, tombstones, settings })
    }

    /// Marks the synced settings as changed now (call after the user saves Settings).
    pub fn touch_settings(&self) -> Result<()> {
        self.db
            .execute(
                &format!("INSERT INTO setting (key, value) VALUES (?1, {NOW}) ON CONFLICT(key) DO UPDATE SET value = {NOW}"),
                [SETTINGS_STAMP],
            )
            .map(drop)
    }

    /// Makes the local library exactly `lib` (one transaction). Keeps local usage counts.
    /// Parents that are gone, or that would make a loop, put the item at the top level.
    pub fn apply_sync(&mut self, lib: &Library) -> Result<()> {
        let tx = self.db.transaction()?;
        if let Some(s) = &lib.settings {
            let set = "INSERT INTO setting (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2";
            for (k, v) in s.values.iter().filter(|(k, _)| SYNCED_SETTINGS.contains(&k.as_str())) {
                tx.execute(set, [k, v])?;
            }
            tx.execute(set, [SETTINGS_STAMP, &s.updated_at])?;
        }
        let mut ids: HashMap<&str, i64> = HashMap::new();
        for f in &lib.folders {
            tx.execute(
                "INSERT INTO folder (uid, name, updated_at, parent_id, hotkey, color) VALUES (?1, ?2, ?3, NULL, ?4, ?5)
                 ON CONFLICT(uid) DO UPDATE SET name = ?2, updated_at = ?3, parent_id = NULL, hotkey = ?4, color = ?5",
                params![f.uid, f.name, f.updated_at, f.hotkey, f.color],
            )?;
            ids.insert(&f.uid, tx.query_row("SELECT id FROM folder WHERE uid = ?1", [&f.uid], |r| r.get(0))?);
        }
        for f in &lib.folders {
            let (id, parent) = (ids[f.uid.as_str()], f.parent.as_deref().and_then(|p| ids.get(p)).copied());
            if parent.is_some() && !creates_loop(&tx, id, parent)? {
                tx.execute("UPDATE folder SET parent_id = ?2 WHERE id = ?1", params![id, parent])?;
            }
        }
        for s in &lib.snippets {
            let folder = s.folder.as_deref().and_then(|u| ids.get(u)).copied();
            let mode = if s.immediate { "immediate" } else { "word" };
            tx.execute(
                "INSERT INTO snippet (uid, folder_id, name, trigger, body, mode, case_sensitive, enabled, hotkey, updated_at, position, color)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
                 ON CONFLICT(uid) DO UPDATE SET folder_id = ?2, name = ?3, trigger = ?4, body = ?5, mode = ?6,
                   case_sensitive = ?7, enabled = ?8, hotkey = ?9, updated_at = ?10, position = ?11, color = ?12",
                params![s.uid, folder, s.name, s.trigger, s.body, mode, s.case_sensitive, s.enabled, s.hotkey, s.updated_at, s.position, s.color],
            )?;
        }
        // everything not in `lib` goes: phrases first, so no folder cascade can reach a live one
        let live: HashSet<&str> = lib.folders.iter().map(|f| f.uid.as_str()).chain(lib.snippets.iter().map(|s| s.uid.as_str())).collect();
        for table in ["snippet", "folder"] {
            let uids: Vec<String> =
                tx.prepare(&format!("SELECT uid FROM {table} WHERE shared IS NULL"))?.query_map([], |r| r.get(0))?.collect::<Result<_>>()?;
            for uid in uids.iter().filter(|u| !live.contains(u.as_str())) {
                tx.execute(&format!("DELETE FROM {table} WHERE uid = ?1"), [uid])?;
            }
        }
        tx.execute("DELETE FROM tombstone", [])?; // the triggers above wrote local ones: keep the merged set only
        for t in &lib.tombstones {
            tx.execute("INSERT INTO tombstone (uid, deleted_at) VALUES (?1, ?2)", params![t.uid, t.deleted_at])?;
        }
        tx.commit()
    }

    /// Undo: makes the own library `old` again. What differs from now is stamped now, so the
    /// restored state also wins the next sync (with its old stamp it would lose to the edit, or to
    /// the tombstone of what was deleted). Settings and usage counts stay as they are.
    pub fn restore(&mut self, old: &Library) -> Result<()> {
        let cur = self.sync_snapshot()?;
        let now: String = self.db.query_row(&format!("SELECT {NOW}"), [], |r| r.get(0))?;
        let mut lib = old.clone();
        lib.settings = None;
        for f in lib.folders.iter_mut().filter(|f| !cur.folders.contains(f)) {
            f.updated_at.clone_from(&now);
        }
        for s in lib.snippets.iter_mut().filter(|s| !cur.snippets.contains(s)) {
            s.updated_at.clone_from(&now);
        }
        let live: HashSet<String> = lib.folders.iter().map(|f| f.uid.clone()).chain(lib.snippets.iter().map(|s| s.uid.clone())).collect();
        let gone: Vec<String> = cur.folders.iter().map(|f| &f.uid).chain(cur.snippets.iter().map(|s| &s.uid)).filter(|u| !live.contains(*u)).cloned().collect();
        lib.tombstones = cur.tombstones.into_iter().filter(|t| !live.contains(&t.uid)).collect();
        lib.tombstones.extend(gone.into_iter().map(|uid| Tombstone { uid, deleted_at: now.clone() }));
        self.apply_sync(&lib)
    }

    /// Replaces the libraries shared with this user. Each one becomes a top-level folder named after
    /// its owner, holding the owner's tree (read-only; shortcuts stay with the owner).
    pub fn set_shared(&mut self, shares: &[Share]) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch("DELETE FROM snippet WHERE shared IS NOT NULL; DELETE FROM folder WHERE shared IS NOT NULL;")?;
        for sh in shares {
            let add_folder = |name: &str, uid: String, color: Option<&str>| -> Result<i64> {
                tx.execute(
                    "INSERT INTO folder (parent_id, name, uid, updated_at, shared, color) VALUES (NULL, ?1, ?2, ?3, ?4, ?5)",
                    params![name, uid, EPOCH, sh.owner, color],
                )?;
                Ok(tx.last_insert_rowid())
            };
            let root = add_folder(&sh.name, format!("s:{}", sh.owner), None)?;
            let mut ids: HashMap<&str, i64> = HashMap::new();
            for f in &sh.library.folders {
                ids.insert(&f.uid, add_folder(&f.name, format!("s:{}:{}", sh.owner, f.uid), f.color.as_deref())?);
            }
            for f in &sh.library.folders {
                let parent = f.parent.as_deref().and_then(|p| ids.get(p)).copied().unwrap_or(root);
                tx.execute("UPDATE folder SET parent_id = ?2 WHERE id = ?1", params![ids[f.uid.as_str()], parent])?;
            }
            for s in &sh.library.snippets {
                let folder = s.folder.as_deref().and_then(|u| ids.get(u)).copied().unwrap_or(root);
                tx.execute(
                    "INSERT INTO snippet (uid, folder_id, name, trigger, body, mode, case_sensitive, enabled, updated_at, shared, position, color)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        format!("s:{}:{}", sh.owner, s.uid),
                        folder,
                        s.name,
                        s.trigger,
                        s.body,
                        if s.immediate { "immediate" } else { "word" },
                        s.case_sensitive,
                        s.enabled,
                        s.updated_at,
                        sh.owner,
                        s.position,
                        s.color
                    ],
                )?;
            }
        }
        tx.commit()
    }

    /// Ids of the read-only folders and phrases (libraries shared with this user).
    pub fn shared_ids(&self) -> Result<(HashSet<i64>, HashSet<i64>)> {
        let ids = |table: &str| -> Result<HashSet<i64>> {
            self.db.prepare(&format!("SELECT id FROM {table} WHERE shared IS NOT NULL"))?.query_map([], |r| r.get(0))?.collect()
        };
        Ok((ids("folder")?, ids("snippet")?))
    }
}

/// A library someone shared with this user: owner's id, the folder name shown here, their phrases.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub owner: String,
    pub name: String,
    pub library: Library,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entry;

    fn uid_of(s: &Store, name: &str) -> String {
        s.sync_snapshot().unwrap().snippets.into_iter().find(|x| x.name == name).unwrap().uid
    }

    #[test]
    fn deletes_leave_tombstones_even_when_cascaded() {
        let s = Store::open_in_memory().unwrap();
        let f = s.add_folder(None, "F").unwrap();
        s.save(&Entry::new(Some(f), "a", "a", "x")).unwrap();
        s.save(&Entry::new(None, "b", "b", "x")).unwrap();
        let snap = s.sync_snapshot().unwrap();
        assert!(snap.folders[0].uid.len() == 32 && snap.tombstones.is_empty());
        assert!(snap.snippets.iter().all(|x| x.updated_at.len() == 23), "ms precision: {:?}", snap.snippets);
        let a_uid = uid_of(&s, "a");
        s.delete_folder(f).unwrap();
        let gone: Vec<String> = s.sync_snapshot().unwrap().tombstones.into_iter().map(|t| t.uid).collect();
        assert!(gone.contains(&a_uid) && gone.contains(&snap.folders[0].uid), "cascade wrote tombstones: {gone:?}");
    }

    #[test]
    fn restore_undoes_delete_and_add_and_wins_the_next_sync() {
        let mut s = Store::open_in_memory().unwrap();
        let f = s.add_folder(None, "F").unwrap();
        s.save(&Entry::new(Some(f), "a", "a", "x")).unwrap();
        let before = s.sync_snapshot().unwrap();
        s.delete_folder(f).unwrap();
        s.save(&Entry::new(None, "new", "n", "y")).unwrap();
        let after = s.sync_snapshot().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2)); // stamps have ms precision; a person is slower
        s.restore(&before).unwrap();
        let back = s.sync_snapshot().unwrap();
        let names = |l: &Library| l.snippets.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
        assert!(back.same_content(&before) && !back.same_content(&after) && back != before, "only the stamps differ");
        assert_eq!(names(&back), ["a"]);
        assert_eq!(back.folders.len(), 1);
        assert!(back.tombstones.iter().all(|t| t.uid != before.folders[0].uid), "restored folder not tombstoned");
        // the other PC still has the state before the undo: the undo must win the merge
        assert_eq!(names(&merge(&after, &back)), ["a"]);
        assert_eq!(merge(&after, &back).folders.len(), 1);
    }

    #[test]
    fn manual_order_then_back_to_alphabetical_and_synced() {
        let mut pc1 = Store::open_in_memory().unwrap();
        let f = pc1.add_folder(None, "F").unwrap();
        let ids: Vec<i64> = ["a", "b", "c"].iter().map(|n| pc1.save(&Entry::new(Some(f), n, "", "x")).unwrap()).collect();
        let names = |s: &Store| s.entries().unwrap().into_iter().map(|e| e.name).collect::<Vec<_>>();
        pc1.reorder(&[ids[2], ids[0], ids[1]]).unwrap();
        assert_eq!(names(&pc1), ["c", "a", "b"]);
        let mut pc2 = Store::open_in_memory().unwrap();
        pc2.apply_sync(&pc1.sync_snapshot().unwrap()).unwrap();
        assert_eq!(names(&pc2), ["c", "a", "b"], "order travels with sync");
        let mut moved = pc1.entries().unwrap().into_iter().find(|e| e.name == "c").unwrap();
        moved.folder_id = None;
        pc1.save(&moved).unwrap(); // another folder: its old place means nothing there
        assert_eq!(pc1.entries().unwrap().iter().find(|e| e.name == "c").unwrap().folder_id, None);
        pc1.sort_folder(Some(f)).unwrap();
        assert_eq!(names(&pc1), ["a", "b", "c"]);
    }

    #[test]
    fn shared_library_is_read_only_copy_outside_own_sync() {
        let owner = Store::open_in_memory().unwrap();
        let f = owner.add_folder(None, "Clienti").unwrap();
        let sub = owner.add_folder(Some(f), "Mail").unwrap();
        owner.save(&Entry::new(Some(sub), "Saluti", "sal", "Cordiali saluti")).unwrap();
        let shared = Share { owner: "u1".into(), name: "Marco Spagnuolo".into(), library: owner.sync_snapshot().unwrap() };

        let mut me = Store::open_in_memory().unwrap();
        me.save(&Entry::new(None, "mine", "m", "x")).unwrap();
        let mine = me.sync_snapshot().unwrap();
        me.set_shared(&[shared.clone()]).unwrap();
        me.set_shared(&[shared]).unwrap(); // a refresh replaces, no duplicates

        let folders = me.folders().unwrap();
        let root = folders.iter().find(|f| f.name == "Marco Spagnuolo").unwrap();
        let clienti = folders.iter().find(|f| f.name == "Clienti").unwrap();
        let mail = folders.iter().find(|f| f.name == "Mail").unwrap();
        assert_eq!((root.parent_id, clienti.parent_id, mail.parent_id), (None, Some(root.id), Some(clienti.id)));
        assert_eq!(me.entries().unwrap().len(), 2);
        assert!(me.engine_snippets().unwrap().iter().any(|s| s.trigger == "sal"), "shared phrases expand");
        let (sf, se) = me.shared_ids().unwrap();
        assert_eq!((sf.len(), se.len()), (3, 1));

        assert_eq!(me.sync_snapshot().unwrap(), mine, "shared copies stay out of my own sync, no tombstones");
        me.apply_sync(&mine).unwrap();
        assert_eq!(me.entries().unwrap().len(), 2, "my own sync keeps them");
        me.set_shared(&[]).unwrap();
        assert_eq!((me.entries().unwrap().len(), me.folders().unwrap().len()), (1, 0));
        assert!(me.sync_snapshot().unwrap().tombstones.is_empty());
    }

    #[test]
    fn settings_follow_the_user_newest_wins() {
        let mut pc1 = Store::open_in_memory().unwrap();
        let mut pc2 = Store::open_in_memory().unwrap();
        pc2.set_setting("run_as_admin", "on").unwrap();
        assert!(pc1.sync_snapshot().unwrap().settings.is_none(), "never changed: nothing to send");
        pc1.set_setting("lang", "en").unwrap();
        pc1.set_setting("run_as_admin", "off").unwrap(); // machine-specific: stays on pc1
        pc1.touch_settings().unwrap();
        let cloud = merge(&pc1.sync_snapshot().unwrap(), &Library::default());
        pc2.apply_sync(&merge(&pc2.sync_snapshot().unwrap(), &cloud)).unwrap();
        assert_eq!(pc2.setting("lang").unwrap().as_deref(), Some("en"));
        assert_eq!(pc2.setting("run_as_admin").unwrap().as_deref(), Some("on"));

        std::thread::sleep(std::time::Duration::from_millis(5));
        pc2.set_setting("lang", "it").unwrap();
        pc2.touch_settings().unwrap();
        let cloud = merge(&pc2.sync_snapshot().unwrap(), &cloud);
        pc1.apply_sync(&merge(&pc1.sync_snapshot().unwrap(), &cloud)).unwrap();
        assert_eq!(pc1.setting("lang").unwrap().as_deref(), Some("it"), "the newer change wins");
    }

    #[test]
    fn two_pcs_converge_newest_edit_wins_and_deletions_travel() {
        let mut pc1 = Store::open_in_memory().unwrap();
        let mut pc2 = Store::open_in_memory().unwrap();
        let f = pc1.add_folder(None, "Lavoro").unwrap();
        pc1.set_folder_hotkey(f, Some("Ctrl+Alt+L")).unwrap();
        pc1.set_folder_color(f, Some("#2f7de1")).unwrap();
        let mut keep = Entry { color: Some("folder".into()), ..Entry::new(Some(f), "keep", "k", "v1") };
        keep.id = pc1.save(&keep).unwrap();
        pc1.save(&Entry::new(Some(f), "tagged", "t", "x")).unwrap();
        let gone = pc1.save(&Entry::new(None, "gone", "g", "x")).unwrap();

        // PC1 uploads, PC2 (empty) downloads
        let cloud = merge(&pc1.sync_snapshot().unwrap(), &Library::default());
        pc2.apply_sync(&merge(&pc2.sync_snapshot().unwrap(), &cloud)).unwrap();
        assert_eq!(pc2.sync_snapshot().unwrap(), cloud, "PC2 has the whole library");
        assert_eq!(pc2.folders().unwrap()[0].name, "Lavoro");
        assert_eq!(pc2.folders().unwrap()[0].hotkey.as_deref(), Some("Ctrl+Alt+L"), "folder shortcut synced");
        assert_eq!(pc2.folders().unwrap()[0].color.as_deref(), Some("#2f7de1"), "folder colour synced");
        assert_eq!(pc2.entries().unwrap().iter().find(|e| e.name == "keep").unwrap().color.as_deref(), Some("folder"), "phrase colour synced");

        // PC1 deletes "gone"; later PC2 edits "keep" and adds a phrase
        std::thread::sleep(std::time::Duration::from_millis(5));
        pc1.delete(gone).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut k2 = pc2.entries().unwrap().into_iter().find(|e| e.name == "keep").unwrap();
        k2.body = "v2".into();
        pc2.save(&k2).unwrap();
        pc2.save(&Entry::new(None, "new on pc2", "n", "x")).unwrap();

        let cloud = merge(&pc1.sync_snapshot().unwrap(), &cloud); // PC1 syncs
        pc1.apply_sync(&cloud).unwrap();
        let cloud = merge(&pc2.sync_snapshot().unwrap(), &cloud); // PC2 syncs
        pc2.apply_sync(&cloud).unwrap();
        let cloud = merge(&pc1.sync_snapshot().unwrap(), &cloud); // PC1 again
        pc1.apply_sync(&cloud).unwrap();

        for pc in [&pc1, &pc2] {
            let names: Vec<(String, String)> = pc.entries().unwrap().into_iter().map(|e| (e.name, e.body)).collect();
            assert_eq!(
                names,
                [("keep".into(), "v2".into()), ("new on pc2".into(), "x".into()), ("tagged".into(), "x".into())]
            );
        }
        assert_eq!(pc1.sync_snapshot().unwrap(), pc2.sync_snapshot().unwrap());

        // a deletion older than an edit loses
        let uid = uid_of(&pc1, "tagged");
        let mut lib = pc1.sync_snapshot().unwrap();
        lib.tombstones.push(Tombstone { uid: uid.clone(), deleted_at: EPOCH.into() });
        let merged = merge(&lib, &Library::default());
        assert!(merged.snippets.iter().any(|s| s.uid == uid) && !merged.tombstones.iter().any(|t| t.uid == uid));
    }

    #[test]
    fn folder_deleted_elsewhere_keeps_newer_phrase_at_top_level() {
        let pc1 = Store::open_in_memory().unwrap();
        let mut pc2 = Store::open_in_memory().unwrap();
        let f = pc1.add_folder(None, "F").unwrap();
        pc1.save(&Entry::new(Some(f), "old", "o", "x")).unwrap();
        let cloud = merge(&pc1.sync_snapshot().unwrap(), &Library::default());
        pc2.apply_sync(&cloud).unwrap();

        std::thread::sleep(std::time::Duration::from_millis(5)); // a deletion in the same ms as the edit loses
        pc1.delete_folder(f).unwrap(); // takes "old" with it
        std::thread::sleep(std::time::Duration::from_millis(5));
        let f2 = pc2.folders().unwrap()[0].id;
        pc2.save(&Entry::new(Some(f2), "added later", "a", "x")).unwrap();

        let cloud = merge(&pc1.sync_snapshot().unwrap(), &cloud);
        let cloud = merge(&pc2.sync_snapshot().unwrap(), &cloud);
        pc2.apply_sync(&cloud).unwrap();
        assert!(pc2.folders().unwrap().is_empty());
        let left = pc2.entries().unwrap();
        assert_eq!((left.len(), left[0].name.as_str(), left[0].folder_id), (1, "added later", None));
    }

    #[test]
    fn crossed_folder_moves_never_hide_folders() {
        let mut s = Store::open_in_memory().unwrap();
        s.add_folder(None, "A").unwrap();
        s.add_folder(None, "B").unwrap();
        let mut lib = s.sync_snapshot().unwrap();
        let (ua, ub) = (lib.folders[0].uid.clone(), lib.folders[1].uid.clone());
        lib.folders[0].parent = Some(ub); // PC1 moved A under B, PC2 moved B under A
        lib.folders[1].parent = Some(ua);
        s.apply_sync(&lib).unwrap();
        let roots = s.folders().unwrap().into_iter().filter(|f| f.parent_id.is_none()).count();
        assert_eq!(roots, 1, "one of the two stays at the top level");
    }

    #[test]
    fn pristine_seed_and_v6_on_old_database() {
        let s = Store::open_in_memory().unwrap();
        s.save(&Entry::new(None, "n", "t", "b")).unwrap();
        assert!(!s.sync_snapshot().unwrap().is_pristine());
        s.db.execute_batch(&format!("UPDATE snippet SET updated_at = '{EPOCH}'")).unwrap();
        assert!(s.sync_snapshot().unwrap().is_pristine());

        // a V5 database gets uids and ms timestamps
        let db = rusqlite::Connection::open_in_memory().unwrap();
        for sql in &crate::MIGRATIONS[..5] {
            db.execute_batch(sql).unwrap();
        }
        db.pragma_update(None, "user_version", 5).unwrap();
        db.execute_batch("INSERT INTO folder (id, name) VALUES (1, 'F'); INSERT INTO snippet (folder_id, name, body, updated_at) VALUES (1, 'a', 'x', '2026-11-08 10:00:00');").unwrap();
        let s = Store::init(db).unwrap();
        let lib = s.sync_snapshot().unwrap();
        assert_eq!(lib.snippets[0].updated_at, "2026-11-08 10:00:00.000");
        assert_eq!(lib.snippets[0].folder.as_ref(), Some(&lib.folders[0].uid));
    }
}
