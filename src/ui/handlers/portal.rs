// SPDX-FileCopyrightText: 2026 Spencer
// SPDX-License-Identifier: AGPL-3.0-only

use crate::config::Config as AletheiaConfig;
use crate::portal;
use crate::ui::app::{App, GameLogic, NotificationLogic, PortalLogic};
use slint::ComponentHandle;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn prompt_if_needed(app: &App) {
    let portal_logic = app.global::<PortalLogic>();

    if !portal_logic.get_visible()
        && let Some(path) = portal::next_prompt()
    {
        portal_logic.set_path(path.to_string_lossy().as_ref().into());
        portal_logic.set_visible(true);
    }
}

pub fn setup(app: &slint::Weak<App>, config: &Rc<RefCell<AletheiaConfig>>) {
    let app = app.upgrade().unwrap();
    let portal_logic = app.global::<PortalLogic>();

    portal_logic.on_grant({
        let app_weak = app.as_weak();
        let cfg = Rc::clone(config);

        move || {
            let app = app_weak.upgrade().unwrap();
            let cfg = Rc::clone(&cfg);
            let expected = PathBuf::from(app.global::<PortalLogic>().get_path().as_str());

            slint::spawn_local(async move {
                let picked = rfd::AsyncFileDialog::new()
                    .set_title("Select the folder to grant access to")
                    .set_directory(&expected)
                    .pick_folder()
                    .await;

                let Some(picked) = picked else {
                    return;
                };

                let Some(folder) = portal::grant_candidate(&expected, picked.path()) else {
                    app.global::<NotificationLogic>().invoke_show_error("PORTAL_WRONG_FOLDER".into());
                    return;
                };

                {
                    let mut cfg = cfg.borrow_mut();

                    cfg.granted_folders.retain(|granted| granted.host != folder.host);
                    cfg.granted_folders.push(folder);

                    AletheiaConfig::save(&cfg);
                    portal::init(&cfg);
                }

                app.global::<PortalLogic>().set_visible(false);
                app.global::<GameLogic>().invoke_refresh_games();
            })
            .unwrap();
        }
    });

    portal_logic.on_not_now({
        let app_weak = app.as_weak();

        move || {
            let app = app_weak.upgrade().unwrap();
            let portal_logic = app.global::<PortalLogic>();

            portal::skip_for_session(Path::new(portal_logic.get_path().as_str()));
            portal_logic.set_visible(false);
            prompt_if_needed(&app);
        }
    });

    portal_logic.on_never_ask({
        let app_weak = app.as_weak();
        let cfg = Rc::clone(config);

        move || {
            let app = app_weak.upgrade().unwrap();
            let portal_logic = app.global::<PortalLogic>();
            let path = PathBuf::from(portal_logic.get_path().as_str());

            {
                let mut cfg = cfg.borrow_mut();

                if !cfg.declined_folders.contains(&path) {
                    cfg.declined_folders.push(path);
                }

                AletheiaConfig::save(&cfg);
                portal::init(&cfg);
            }

            portal_logic.set_visible(false);
            prompt_if_needed(&app);
        }
    });
}
