//! autoscan fork: the Auto Scan settings: the on/off toggle, the watched
//! folders (Add folder, Remove beside each) and the two intervals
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
    /// A minutes field holds a value that won't be saved: (interval,
    /// uninstall check).
    pub invalid: (bool, bool),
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

    fn auto_scan_toggle_ask(&mut self, cx: &mut Context<Self>) {
        let mut s = settings();
        if s.enabled {
            s.ask = !s.ask;
            self.auto_scan_save(&s, cx);
        }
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
        let parsed = auto_scan::parse_minutes(&text);
        // the warning shows while the typed value is out of range
        let invalid = parsed.is_none() && !revert;
        let flag = if uninstall {
            &mut self.auto_scan.invalid.1
        } else {
            &mut self.auto_scan.invalid.0
        };
        if *flag != invalid {
            *flag = invalid;
            cx.notify();
        }
        if let Some(minutes) = parsed {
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

    /// The Auto Scan panel, built like the other panels: a checkbox with
    /// its hint (`hinted`), path boxes with an Outline button beside them
    /// (Downloads folder / Change) and full-width hinted fields (Max
    /// download speed).
    pub(super) fn auto_scan_panel(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = settings();
        let off = !s.enabled;
        let field_hint = |text: SharedString| {
            div()
                .text_size(px(11.67))
                .text_color(hex(theme::BODY))
                .child(text)
        };
        let small_hint = |text: SharedString| {
            div()
                .text_size(px(theme::SMALL_SIZE))
                .text_color(theme::with_alpha(hex(theme::BODY), 0.6))
                .child(text)
        };

        // the toggles: `SettingsPage::hinted`, saved in the autoScan object
        let hinted = |id: &'static str,
                      checked: bool,
                      enabled: bool,
                      label: SharedString,
                      hint: SharedString| {
            div()
                .id(id)
                .flex()
                .items_start()
                .gap(px(8.))
                .map(super::group_checkbox)
                .when(!enabled, |d| d.opacity(theme::DISABLED_OPACITY))
                .when(enabled, |d| d.cursor_pointer())
                .child(checkbox(
                    SharedString::from(format!("{id}-box")),
                    checked,
                    "",
                    false,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(
                            div()
                                .min_h(px(21.))
                                .text_color(hex(theme::BODY))
                                .child(label),
                        )
                        .child(small_hint(hint).min_h(px(19.))),
                )
        };
        let toggle = hinted(
            "auto-scan-enabled",
            s.enabled,
            true,
            tr("settings.auto_scan_enabled"),
            tr("settings.auto_scan_description"),
        )
        .on_click(cx.listener(|page, _, _, cx| page.auto_scan_toggle(cx)));
        let ask = hinted(
            "auto-scan-ask",
            s.ask,
            !off,
            tr("settings.auto_scan_ask"),
            tr("settings.auto_scan_ask_hint"),
        )
        .when(!off, |d| {
            d.on_click(cx.listener(|page, _, _, cx| page.auto_scan_toggle_ask(cx)))
        });

        let mut folders = div().flex().flex_col().gap(px(8.));
        if s.folders.is_empty() {
            folders = folders.child(small_hint(tr("settings.auto_scan_no_folders")));
        }
        for (i, folder) in s.folders.iter().enumerate() {
            let path = folder.clone();
            let exists = folder.is_dir();
            folders = folders.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(super::path_box(folder.to_string_lossy().into_owned()))
                            .child(
                                button(("auto-scan-remove", i), ButtonTheme::Outline)
                                    .label(tr("settings.remove"))
                                    .disabled(off)
                                    .on_click(cx.listener(move |page, _, _, cx| {
                                        page.auto_scan_remove(path.clone(), cx)
                                    })),
                            ),
                    )
                    .when(!exists, |d| {
                        d.child(small_hint(tr("settings.auto_scan_folder_missing")))
                    }),
            );
        }
        folders = folders.child(
            div().flex().child(
                button("auto-scan-add", ButtonTheme::Outline)
                    .label(tr("settings.add_folder"))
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

        let range = |default: u64, invalid: bool| {
            if invalid {
                return div()
                    .text_size(px(11.67))
                    .text_color(hex(theme::ERROR))
                    .child(tr_with(
                        "settings.auto_scan_minutes_invalid",
                        &[
                            ("min", auto_scan::MIN_MINUTES.to_string().into()),
                            ("max", auto_scan::MAX_MINUTES.to_string().into()),
                        ],
                    ));
            }
            field_hint(tr_with(
                "settings.auto_scan_minutes_hint",
                &[("default", default.to_string().into())],
            ))
        };
        let minutes = |id: &'static str,
                       label: SharedString,
                       state: &gpui::Entity<gpui_elements::editable_text::EditableTextState>,
                       default: u64,
                       invalid: bool| {
            // off: the value in a box that can't be edited
            let control = if off {
                super::path_box(state.read(cx).as_str().to_string()).into_any_element()
            } else {
                text_field(
                    id,
                    state,
                    SharedString::from(default.to_string()),
                    FieldTheme::Primary,
                )
                .into_any_element()
            };
            hinted_field(label, control, range(default, invalid && !off), None)
        };

        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(group(tr("settings.behavior")).child(toggle).child(ask))
            .child(
                group(tr("settings.auto_scan_folders"))
                    .child(folders.when(off, |d| d.opacity(theme::DISABLED_OPACITY))),
            )
            .child(
                group(tr("settings.auto_scan_timing")).child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(16.))
                        .when(off, |d| d.opacity(theme::DISABLED_OPACITY))
                        .child(minutes(
                            "auto-scan-interval",
                            tr("settings.auto_scan_interval"),
                            &self.scan_interval,
                            auto_scan::DEFAULT_INTERVAL_MINUTES,
                            self.auto_scan.invalid.0,
                        ))
                        .child(minutes(
                            "auto-scan-uninstall",
                            tr("settings.auto_scan_uninstall"),
                            &self.scan_uninstall,
                            auto_scan::DEFAULT_UNINSTALL_MINUTES,
                            self.auto_scan.invalid.1,
                        )),
                ),
            )
            .into_any_element()
    }
}
