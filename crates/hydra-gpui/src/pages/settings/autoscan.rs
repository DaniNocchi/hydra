//! autoscan fork: the Auto Scan settings: the on/off toggle, the watched
//! folders (+ to add one, − beside each to remove it) and the two intervals
//! in minutes. Everything is saved under the `autoScan` preference
//! (`hydra_core::auto_scan::Settings`); `services::auto_scan` picks the
//! changes up on its next tick.

use std::path::PathBuf;

use gpui::{AnyElement, Context, ParentElement, SharedString, Styled, Window, div, prelude::*, px};
use hydra_core::auto_scan::{self, Settings};

use super::{SettingsPage, group, hinted_field};
use crate::app::{tr, tr_with};
use crate::components::checkbox::checkbox;
use crate::components::text_field::{FieldTheme, text_field};
use crate::components::{ButtonTheme, button};
use crate::services::auto_scan::settings;
use crate::theme::{self, hex};
use crate::ui_thread;

#[derive(Default)]
pub(crate) struct State {
    /// Why the last picked folder wasn't added.
    pub error: Option<SharedString>,
    /// The typing debounce: only the newest change saves.
    pub generation: u64,
}

impl SettingsPage {
    fn auto_scan_save(&mut self, settings: &Settings, cx: &mut Context<Self>) {
        self.set_pref(auto_scan::PREF, settings.to_value(), cx);
    }

    fn auto_scan_toggle(&mut self, cx: &mut Context<Self>) {
        let mut s = settings();
        s.enabled = !s.enabled;
        self.auto_scan_save(&s, cx);
    }

    fn auto_scan_remove(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        let mut s = settings();
        s.folders.retain(|f| *f != folder);
        self.auto_scan.error = None;
        self.auto_scan_save(&s, cx);
    }

    fn auto_scan_add(&mut self, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        ui_thread::spawn(
            "pick-auto-scan-folder",
            move || {
                if let Some(path) = std::env::var_os("HYDRA_DEV_PICK_FOLDERS") {
                    return Some(PathBuf::from(path));
                }
                crate::services::file_dialog::FileDialog::new().pick_folder()
            },
            move |picked: Option<PathBuf>, cx| {
                let Some(picked) = picked else { return };
                let _ = weak.update(cx, |page, cx| {
                    let mut s = settings();
                    if !auto_scan::can_add(&s.folders, &picked) {
                        page.auto_scan.error = Some(tr("settings.auto_scan_folder_overlaps"));
                        cx.notify();
                        return;
                    }
                    page.auto_scan.error = None;
                    s.folders.push(picked);
                    page.auto_scan_save(&s, cx);
                });
            },
        );
    }

    /// Typing in a minutes field: a valid value is saved once the typing
    /// pauses (the field keeps whatever was typed until it loses focus).
    pub(super) fn auto_scan_debounce_minutes(&mut self, uninstall: bool, cx: &mut Context<Self>) {
        self.auto_scan.generation += 1;
        let generation = self.auto_scan.generation;
        cx.spawn(async move |page, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(800))
                .await;
            let _ = page.update(cx, |page, cx| {
                if page.auto_scan.generation == generation {
                    page.auto_scan_apply_minutes(uninstall, false, cx);
                }
            });
        })
        .detach();
    }

    /// A minutes field lost focus: a valid value is saved, anything else
    /// goes back to the stored one.
    pub(super) fn auto_scan_commit_minutes(&mut self, uninstall: bool, cx: &mut Context<Self>) {
        self.auto_scan.generation += 1;
        self.auto_scan_apply_minutes(uninstall, true, cx);
    }

    fn auto_scan_apply_minutes(&mut self, uninstall: bool, revert: bool, cx: &mut Context<Self>) {
        let field = if uninstall {
            self.scan_uninstall.clone()
        } else {
            self.scan_interval.clone()
        };
        let text = field.read(cx).as_str().to_string();
        let mut s = settings();
        if let Some(minutes) = auto_scan::parse_minutes(&text) {
            let stored = if uninstall {
                &mut s.uninstall_minutes
            } else {
                &mut s.interval_minutes
            };
            if *stored != minutes {
                *stored = minutes;
                self.auto_scan_save(&s, cx);
            }
        }
        if !revert {
            return;
        }
        let shown = if uninstall {
            s.uninstall_minutes
        } else {
            s.interval_minutes
        }
        .to_string();
        field.update(cx, |t, cx| {
            if t.as_str() != shown {
                t.emplace(&shown, cx)
            }
        });
        cx.notify();
    }

    /// The minutes fields from the stored settings.
    pub(super) fn auto_scan_fill(&mut self, cx: &mut Context<Self>) {
        let s = settings();
        let interval = s.interval_minutes.to_string();
        let uninstall = s.uninstall_minutes.to_string();
        self.scan_interval
            .update(cx, |t, cx| t.emplace(&interval, cx));
        self.scan_uninstall
            .update(cx, |t, cx| t.emplace(&uninstall, cx));
    }

    /// The Auto Scan panel.
    pub(super) fn auto_scan_panel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = settings();
        let off = !s.enabled;
        let hint = |text: SharedString| {
            div()
                .text_size(px(11.67))
                .text_color(hex(theme::BODY))
                .child(text)
        };

        let mut folders = div().flex().flex_col().gap(px(8.));
        if s.folders.is_empty() {
            folders = folders.child(hint(tr("settings.auto_scan_no_folders")));
        }
        for (i, folder) in s.folders.iter().enumerate() {
            let path = folder.clone();
            let exists = folder.is_dir();
            folders = folders.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button(("auto-scan-remove", i), ButtonTheme::Outline)
                            .small(true)
                            .glyph("dash", 14.)
                            .disabled(off)
                            .on_click(cx.listener(move |page, _, _, cx| {
                                page.auto_scan_remove(path.clone(), cx)
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(hex(if exists { theme::BODY } else { theme::MUTED }))
                            .child(SharedString::from(folder.to_string_lossy().into_owned())),
                    )
                    .when(!exists, |d| {
                        d.child(hint(tr("settings.auto_scan_folder_missing")))
                    }),
            );
        }
        folders = folders.child(
            div().flex().child(
                button("auto-scan-add", ButtonTheme::Outline)
                    .small(true)
                    .glyph("plus", 14.)
                    .label(tr("settings.auto_scan_add_folder"))
                    .disabled(off)
                    .on_click(cx.listener(|page, _, _, cx| page.auto_scan_add(cx))),
            ),
        );
        if let Some(error) = self.auto_scan.error.clone() {
            folders = folders.child(
                div()
                    .text_size(px(theme::SMALL_SIZE))
                    .text_color(hex(theme::ERROR))
                    .child(error),
            );
        }

        let range = |default: u64| {
            tr_with(
                "settings.auto_scan_minutes_hint",
                &[
                    ("min", auto_scan::MIN_MINUTES.to_string().into()),
                    ("max", auto_scan::MAX_MINUTES.to_string().into()),
                    ("default", default.to_string().into()),
                ],
            )
        };

        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                group(tr("settings.auto_scan_general"))
                    .child(
                        checkbox(
                            "auto-scan-enabled",
                            s.enabled,
                            tr("settings.auto_scan_enabled"),
                            false,
                        )
                        .on_click(cx.listener(|page, _, _, cx| page.auto_scan_toggle(cx)))
                        .map(super::group_checkbox),
                    )
                    .child(hint(tr("settings.auto_scan_description"))),
            )
            .child(
                group(tr("settings.auto_scan_folders"))
                    .child(div().when(off, |d| d.opacity(0.5)).child(folders)),
            )
            .child(
                group(tr("settings.auto_scan_timing")).child(
                    div()
                        .flex()
                        .flex_col()
                        .when(off, |d| d.opacity(0.5))
                        .child(hinted_field(
                            tr("settings.auto_scan_interval"),
                            text_field(
                                "auto-scan-interval",
                                &self.scan_interval,
                                SharedString::from(auto_scan::DEFAULT_INTERVAL_MINUTES.to_string()),
                                FieldTheme::Primary,
                            )
                            .into_any_element(),
                            hint(range(auto_scan::DEFAULT_INTERVAL_MINUTES)),
                            Some(160.),
                        ))
                        .child(hinted_field(
                            tr("settings.auto_scan_uninstall"),
                            text_field(
                                "auto-scan-uninstall",
                                &self.scan_uninstall,
                                SharedString::from(
                                    auto_scan::DEFAULT_UNINSTALL_MINUTES.to_string(),
                                ),
                                FieldTheme::Primary,
                            )
                            .into_any_element(),
                            hint(range(auto_scan::DEFAULT_UNINSTALL_MINUTES)),
                            Some(160.),
                        )),
                ),
            )
            .into_any_element()
    }
}
