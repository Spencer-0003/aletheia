// SPDX-FileCopyrightText: 2026 Spencer
// SPDX-License-Identifier: AGPL-3.0-only

use crate::config::Config;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
pub struct GrantedFolder {
    pub host: PathBuf,
    pub sandbox: PathBuf
}

impl GrantedFolder {
    fn resolve(&self, path: &Path) -> Option<PathBuf> {
        path.strip_prefix(&self.host).ok().map(|rest| self.sandbox.join(rest))
    }
}

struct State {
    granted: Vec<GrantedFolder>,
    declined: Vec<PathBuf>,
    skipped: Vec<PathBuf>,
    unreadable: Vec<PathBuf>
}

static STATE: Mutex<State> = Mutex::new(State { granted: vec![], declined: vec![], skipped: vec![], unreadable: vec![] });

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap()
}

pub fn init(config: &Config) {
    let mut state = state();

    state.granted.clone_from(&config.granted_folders);
    state.declined.clone_from(&config.declined_folders);
}

pub fn granted_for(host: &Path) -> Option<PathBuf> {
    state().granted.iter().find_map(|folder| folder.resolve(host))
}

pub fn set_unreadable(unreadable: Vec<PathBuf>) {
    state().unreadable = unreadable;
}

pub fn next_prompt() -> Option<PathBuf> {
    let state = state();
    state.unreadable.iter().find(|path| !state.declined.contains(path) && !state.skipped.contains(path)).cloned()
}

pub fn skip_for_session(path: &Path) {
    state().skipped.push(path.to_owned());
}

pub fn grant_candidate(expected_host: &Path, picked: &Path) -> Option<GrantedFolder> {
    let looks_right = state().unreadable.iter().find(|(path, _)| path == expected_host)?.1;

    let host = host_path_of(picked).unwrap_or_else(|| expected_host.to_owned());
    let folder = GrantedFolder { host, sandbox: picked.to_owned() };

    folder.resolve(expected_host).filter(|path| looks_right(path)).map(|_| folder)
}

fn host_path_of(sandbox_path: &Path) -> Option<PathBuf> {
    let mut value = xattr::get(sandbox_path, "user.document-portal.host-path").ok()??;

    while value.last() == Some(&0) {
        value.pop(); // 1.19.0 - 1.19.2 null-terminated the value
    }

    Some(PathBuf::from(OsString::from_vec(value)))
}
