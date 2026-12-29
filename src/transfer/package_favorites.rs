use super::{Mailbox, Package};
use crate::{
    favorite_transfer::{self, Label},
    mime::DuplicatePolicy,
    sidebar_order, store,
};
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Palette {
    pub groups: BTreeMap<i64, Label>,
    pub order: Vec<i64>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub detached_senders: BTreeMap<String, Option<i64>>,
}

impl Palette {
    pub fn capture(
        db: &Connection,
        boxes: &[Mailbox],
        used: &HashSet<i64>,
        full: bool,
    ) -> Result<Self> {
        let mut palette = Self::default();
        for row in store::rows(db, "SELECT id,name,color FROM favorite_labels", [])? {
            let id = store::n(&row, "id");
            if full || used.contains(&id) {
                palette.groups.insert(
                    id,
                    Label {
                        name: store::s(&row, "name").into(),
                        color: store::s(&row, "color").into(),
                    },
                );
            }
        }
        palette.order = sidebar_order::label_order(db)?
            .into_iter()
            .filter(|id| *id == 0 || palette.groups.contains_key(id))
            .collect();
        if full {
            let known: HashSet<_> = boxes
                .iter()
                .flat_map(|b| b.favorite_senders.keys())
                .collect();
            let mut stmt = db.prepare("SELECT sender,label_id FROM sender_favorites")?;
            for item in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))? {
                let (sender, label) = item?;
                if !known.contains(&sender) {
                    palette.detached_senders.insert(sender, label);
                }
            }
        }
        Ok(palette)
    }

    pub fn validate(&self, boxes: &[Mailbox]) -> Result<()> {
        ensure!(
            self.groups.len() <= 128,
            "Zu viele Favoritenfarben im Paket."
        );
        for (id, label) in &self.groups {
            ensure!(*id > 0, "Ungültige Favoritengruppe im Paket.");
            label.validate()?;
        }
        let mut ordered = HashSet::new();
        ensure!(
            self.order
                .iter()
                .all(|id| (*id == 0 || self.groups.contains_key(id)) && ordered.insert(id)),
            "Ungültige Reihenfolge der Mail-Favoriten."
        );
        let mut senders = HashMap::new();
        for (sender, label) in boxes
            .iter()
            .flat_map(|b| b.favorite_senders.iter())
            .chain(&self.detached_senders)
        {
            ensure!(
                sender.len() <= 320
                    && store::valid_email(sender)
                    && sender == &sender.to_ascii_lowercase()
                    && label.is_none_or(|id| self.groups.contains_key(&id)),
                "Ungültiger Absenderfavorit im Paket."
            );
            if let Some(old) = senders.insert(sender, label) {
                ensure!(
                    old == label,
                    "Widersprüchliche Favoritenfarbe für einen Absender."
                );
            }
        }
        ensure!(
            boxes
                .iter()
                .flat_map(|b| &b.folders)
                .flat_map(|f| &f.messages)
                .filter_map(|m| m.favorite_label)
                .all(|id| self.groups.contains_key(&id)),
            "Unbekannte Favoritenfarbe im Paket."
        );
        Ok(())
    }
}

pub(super) fn restore(
    db: &Connection,
    package: &Package,
    wanted: &HashSet<&str>,
    policy: DuplicatePolicy,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<()> {
    let Some(palette) = &package.favorites else {
        return Ok(());
    };
    let all = wanted.len() == package.mailboxes.len();
    let boxes: Vec<_> = package
        .mailboxes
        .iter()
        .filter(|b| wanted.contains(b.id.to_string().as_str()))
        .collect();
    let mut needed = HashSet::new();
    let mut senders = BTreeMap::new();
    for b in boxes {
        needed.extend(
            b.folders
                .iter()
                .flat_map(|f| &f.messages)
                .filter_map(|m| m.favorite_label),
        );
        senders.extend(b.favorite_senders.iter());
    }
    if all {
        senders.extend(palette.detached_senders.iter());
    }
    needed.extend(senders.values().filter_map(|id| **id));
    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
    let mut mapped = HashMap::new();
    mapped.insert(0, 0);
    for (id, label) in &palette.groups {
        if all || needed.contains(id) {
            mapped.insert(*id, label.resolve(&tx)?);
        }
    }
    for (sender, label) in senders {
        super::check(cancel)?;
        let local = label
            .map(|id| mapped.get(&id).copied().context("Favoritengruppe fehlt."))
            .transpose()?;
        favorite_transfer::restore_sender(&tx, sender, local, policy)?;
    }
    if mapped.len() > 1 {
        let order: Vec<_> = palette
            .order
            .iter()
            .filter_map(|id| mapped.get(id).copied())
            .collect();
        sidebar_order::restore_labels(&tx, &order)?;
    }
    super::check(cancel)?;
    tx.commit()?;
    Ok(())
}
