use super::*;
use crate::updater::Phase;
use gpui_kit::prelude::FluentBuilder;

impl AppShell {
    pub(super) fn start_update_polling(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |owner, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                if owner
                    .update(cx, |this, cx| {
                        if this.updates.poll(
                            this.settings.automatic_update_checks,
                            this.settings.preview_updates,
                        ) {
                            if this.updates.preparing && this.updates.snapshot.phase == Phase::Error
                            {
                                this.updates.preparing = false;
                                this.cancel_close(cx);
                                this.updates.visible = true;
                            }
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.updates.visible = true;
        self.updates.check(self.settings.preview_updates);
        cx.notify();
    }
    fn save_update_preferences(&mut self, cx: &mut Context<Self>) {
        let receipt = self.settings_writer.save(self.settings.clone());
        cx.spawn(async move |owner, cx| {
            if let Err(error) = receipt
                .recv()
                .await
                .unwrap_or_else(|_| Err("Settings writer stopped".into()))
            {
                let _ = owner.update(cx, |this, cx| {
                    this.status = format!("Update preferences were not saved: {error}");
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn updates_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let s = &self.updates.snapshot;
        let locked = self.close.is_some();
        let progress = match s.phase {
            Phase::Downloading => format!(
                "{:.1} / {:.1} MB",
                s.received as f64 / 1_048_576.,
                s.total as f64 / 1_048_576.
            ),
            Phase::Extracting => format!("{:.0}%", s.progress * 100.),
            Phase::Available => format!("{:.1} MB", s.total as f64 / 1_048_576.),
            _ => String::new(),
        };
        div()
            .p_3()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .bg(cx.theme().muted)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().flex_1().text_sm().child(format!(
                        "Storm {} — {} {}",
                        if s.version.is_empty() {
                            env!("CARGO_PKG_VERSION")
                        } else {
                            &s.version
                        },
                        s.message,
                        progress
                    )))
                    .child(
                        Button::new("updates-hide")
                            .ghost()
                            .small()
                            .icon(IconName::X)
                            .tooltip("Later")
                            .accessibility_label("Hide updates")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.updates.visible = false;
                                cx.notify();
                            })),
                    ),
            )
            .when(!s.notes.is_empty(), |el| {
                el.child(
                    div()
                        .id("update-notes")
                        .max_h(px(100.))
                        .overflow_y_scroll()
                        .text_sm()
                        .child(s.notes.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(s.can_check(), |el| {
                        el.child(
                            Button::new("updates-check")
                                .small()
                                .label("Check again")
                                .disabled(locked)
                                .on_click(cx.listener(|this, _, _, cx| this.check_updates(cx))),
                        )
                    })
                    .when(s.phase == Phase::Available, |el| {
                        el.child(
                            Button::new("updates-download")
                                .primary()
                                .small()
                                .label("Download update")
                                .disabled(locked)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.updates.backend.download();
                                    this.updates.poll(false, false);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(s.cancellable || s.phase == Phase::Available, |el| {
                        el.child(
                            Button::new("updates-cancel")
                                .small()
                                .label("Cancel")
                                .disabled(locked)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.updates.backend.cancel();
                                    this.updates.poll(false, false);
                                    cx.notify();
                                })),
                        )
                    })
                    .when(s.phase == Phase::Ready, |el| {
                        el.child(
                            Button::new("updates-install")
                                .primary()
                                .small()
                                .label("Restart and update")
                                .disabled(locked)
                                .on_click(
                                    cx.listener(|this, _, w, cx| {
                                        this.request_update_restart(w, cx)
                                    }),
                                ),
                        )
                    })
                    .when(s.retry && self.updates.preparing, |el| {
                        el.child(
                            Button::new("updates-retry-restart")
                                .small()
                                .label("Retry restart")
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.updates.backend.retry_install();
                                })),
                        )
                    })
                    .child(
                        Button::new("updates-releases")
                            .ghost()
                            .small()
                            .label("Release notes / manual download")
                            .on_click(|_, _, cx| {
                                cx.open_url("https://github.com/danila718/storm.rs/releases")
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("updates-automatic")
                            .ghost()
                            .small()
                            .label(if self.settings.automatic_update_checks {
                                "✓ Check automatically"
                            } else {
                                "Check automatically"
                            })
                            .disabled(locked)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.automatic_update_checks =
                                    !this.settings.automatic_update_checks;
                                this.save_update_preferences(cx);
                            })),
                    )
                    .child(
                        Button::new("updates-preview")
                            .ghost()
                            .small()
                            .label(if self.settings.preview_updates {
                                "Channel: preview"
                            } else {
                                "Channel: stable"
                            })
                            .disabled(locked || !s.can_check())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.preview_updates = !this.settings.preview_updates;
                                this.save_update_preferences(cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}
