// SPDX-FileCopyrightText: 2025-2026 Spencer
// SPDX-License-Identifier: AGPL-3.0-only

use crate::config::Config;
use crate::dirs::cache;
use crate::scanner::{Game, HeroicScanner, ItchScanner, Scanner, SteamScanner};
use reqwest::{StatusCode, header};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, create_dir_all, read_to_string, write};

#[cfg(all(unix, not(target_os = "macos")))]
use crate::scanner::LutrisScanner;

#[cfg(flatpak_build)]
use crate::portal;

#[cfg(any(windows, target_os = "macos"))]
use crate::scanner::GOGScanner;

#[cfg(windows)]
use crate::scanner::XboxScanner;

const GAMEDB_YAML: &str = include_str!("../resources/gamedb.yaml");

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Network error: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Failed to parse YAML: {0}")]
    Yaml(#[from] serde_yaml::Error)
}

pub type Result<T> = core::result::Result<T, Error>;

#[derive(Clone, Deserialize, Serialize)]
pub struct GameDbEntry {
    pub aliases: Option<Vec<String>>,
    pub files: GameFiles,
    pub store_ids: Option<GameStoreIds>
}

#[derive(Clone, Deserialize, Serialize)]
pub struct GameFiles {
    pub windows: Option<Vec<String>>,
    #[cfg(all(unix, not(target_os = "macos")))]
    pub linux: Option<Vec<String>>,
    #[cfg(target_os = "macos")]
    pub mac: Option<Vec<String>>
}

#[derive(Clone, Deserialize, Serialize)]
pub struct GameStoreIds {
    pub gog: Option<i64>,
    pub steam: Option<u32>
}

#[derive(Deserialize, Serialize)]
struct CustomDbMetadata {
    etag: Option<String>,
    data: HashMap<String, GameDbEntry>
}

#[derive(Default, Deserialize, Serialize)]
struct CustomDbCache {
    databases: HashMap<String, CustomDbMetadata>
}

pub fn parse() -> HashMap<String, GameDbEntry> {
    let gamedb_path = cache().join("gamedb.yaml");

    let mut db: HashMap<String, GameDbEntry> = if gamedb_path.exists() {
        serde_yaml::from_reader(File::open(gamedb_path).unwrap()).unwrap_or_else(|_| {
            log::error!("Failed to parse cached GameDB, falling back to built-in.");
            serde_yaml::from_str(GAMEDB_YAML).expect("Failed to parse GameDB.")
        })
    } else {
        serde_yaml::from_str(GAMEDB_YAML).expect("Failed to parse GameDB.")
    };

    db.extend(load_custom_db_cache().databases.into_values().flat_map(|custom_db| custom_db.data));
    db
}

pub fn get_installed_games() -> Vec<Game> {
    let db = parse();
    scan_installed_games(&db)
}

pub fn get_installed_games_with_db() -> (HashMap<String, GameDbEntry>, Vec<Game>) {
    // Used wherever both the GameDB and installed games are needed (e.g. restore's path validation or looking up a GameDbEntry for backup) without parsing the GameDB twice
    let db = parse();
    let games = scan_installed_games(&db);
    (db, games)
}

fn scan_installed_games(db: &HashMap<String, GameDbEntry>) -> Vec<Game> {
    #[cfg(flatpak_build)]
    portal::clear_unreadable();

    let mut steam_index: HashMap<u32, &String> = HashMap::new();
    let mut gog_index: HashMap<i64, &String> = HashMap::new();
    let mut alias_index: HashMap<&str, &String> = HashMap::new();

    for (name, entry) in db {
        if let Some(ids) = &entry.store_ids {
            if let Some(id) = ids.steam {
                steam_index.insert(id, name);
            }

            if let Some(id) = ids.gog {
                gog_index.insert(id, name);
            }
        }

        if let Some(aliases) = &entry.aliases {
            for alias in aliases {
                alias_index.insert(alias.as_str(), name);
            }
        }
    }

    let mut games = vec![];

    #[cfg(all(unix, not(target_os = "macos")))]
    games.extend(LutrisScanner::get_games());

    #[cfg(any(windows, target_os = "macos"))]
    games.extend(GOGScanner::get_games());

    #[cfg(windows)]
    games.extend(XboxScanner::get_games());

    games.extend(HeroicScanner::get_games());
    games.extend(ItchScanner::get_games());
    games.extend(SteamScanner::get_games());

    #[cfg(flatpak_build)]
    {
        let mut unreadable = vec![];

        let paths = games
            .iter_mut()
            .filter(|game| game.source != "Steam") // Steam is handled inside it's scanner by steamlocate
            .flat_map(|game| [&mut game.installation_dir, &mut game.prefix])
            .flatten();

        for path in paths {
            if path.exists() {
                continue;
            }

            if let Some(granted) = portal::granted_for(path).filter(|granted| granted.exists()) {
                *path = granted;
            } else if let Some(parent) = path.parent()
                && !parent.exists()
                && !unreadable.iter().any(|unreadable| parent.starts_with(unreadable))
            {
                log::warn!("Failed to access {}, possibly blocked by Flatpak.", path.display());
                unreadable.push(parent.to_owned());
            }
        }

        unreadable.sort();
        unreadable.dedup_by(|path, kept| path.starts_with(kept));

        portal::add_unreadable(unreadable);
    }

    games
        .into_iter()
        .filter_map(|mut game| {
            if let Some(id) = game.id {
                let entry = match game.source.as_str() {
                    "GOG" | "Heroic" => gog_index.get(&i64::from(id)),
                    "Steam" => steam_index.get(&id),
                    _ => None
                };

                if let Some(name) = entry {
                    if game.name.as_str() != name.as_str() {
                        game.name.clone_from(*name);
                    }

                    return Some(game);
                }
            }

            if db.contains_key(&game.name) {
                return Some(game);
            }

            let clean_name = game.name.replace(['™', '®'], "").trim().to_owned();
            if db.contains_key(&clean_name) {
                game.name = clean_name;
                return Some(game);
            }

            if let Some(name) = alias_index.get(game.name.as_str()) {
                game.name.clone_from(*name);
                return Some(game);
            }

            alias_index.get(clean_name.as_str()).map(|name| {
                game.name.clone_from(*name);
                game
            })
        })
        .collect()
}

pub fn update() -> Result<bool> {
    let cache_dir = cache();

    let gamedb_path = cache_dir.join("gamedb.yaml");
    let etag_path = cache_dir.join("gamedb.etag");

    create_dir_all(cache_dir)?;

    let previous_etag = etag_path.exists().then(|| read_to_string(&etag_path).ok()).flatten();

    let client = reqwest::blocking::Client::new();
    let mut request = client
        .get("https://raw.githubusercontent.com/Spencer-0003/aletheia/refs/heads/master/resources/gamedb.yaml")
        .header(reqwest::header::USER_AGENT, concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")));

    if let Some(ref etag) = previous_etag {
        request = request.header(header::IF_NONE_MATCH, etag);
    }

    let response = request.send()?.error_for_status()?;
    let status = response.status();

    if status == StatusCode::NOT_MODIFIED {
        return Ok(false);
    }

    let current_etag = response.headers().get(header::ETAG).unwrap();

    write(&etag_path, current_etag.as_bytes())?;
    write(&gamedb_path, response.bytes()?)?;

    Ok(true)
}

fn load_custom_db_cache() -> CustomDbCache {
    let cache_path = cache().join("custom_gamedb.yaml");

    if cache_path.exists() {
        serde_yaml::from_reader(File::open(&cache_path).unwrap()).unwrap_or_else(|_| {
            log::error!("Failed to parse custom GameDB cache.");
            CustomDbCache::default()
        })
    } else {
        CustomDbCache::default()
    }
}

pub fn update_custom(cfg: &Config) -> Result<bool> {
    if cfg.custom_databases.is_empty() {
        return Ok(false);
    }

    let cache_dir = cache();

    let client = reqwest::blocking::Client::new();
    let mut db_cache = load_custom_db_cache();
    let mut updated = false;

    create_dir_all(&cache_dir)?;

    for db in &cfg.custom_databases {
        let mut request = client.get(db).header(header::USER_AGENT, concat!(env!("CARGO_PKG_NAME"), "/", env!("CARGO_PKG_VERSION")));
        let cached_etag = db_cache.databases.get(db).and_then(|meta| meta.etag.as_ref());

        if let Some(etag) = cached_etag {
            request = request.header(header::IF_NONE_MATCH, etag);
        }

        let response = request.send()?.error_for_status()?;

        if response.status() == StatusCode::NOT_MODIFIED {
            continue;
        }

        let etag = response.headers().get(header::ETAG).and_then(|etag| etag.to_str().ok()).map(ToOwned::to_owned);

        db_cache.databases.insert(db.clone(), CustomDbMetadata { etag, data: serde_yaml::from_reader(response)? });
        updated = true;
    }

    if updated {
        db_cache.databases.retain(|url, _| cfg.custom_databases.contains(url));
        serde_yaml::to_writer(File::create(cache_dir.join("custom_gamedb.yaml"))?, &db_cache).unwrap();
    }

    Ok(updated)
}
