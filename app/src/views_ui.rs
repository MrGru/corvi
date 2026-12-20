//! A saved view of notes: table, list, gallery, Kanban board or calendar.
//! Every edit here changes one YAML field of one note (`Store::edit_file`).

use chrono::{Datelike, Duration as Days, NaiveDate};
use nsh_base::{menu, menu_item, theme};
use nsh_core::prelude::*;

use corvi_core::{
    md::Value,
    views::{self, Layout, Record, ViewDef},
};

use crate::{
    store::{FileEdit, store},
    ui::{self, Size, Variant},
};

const LAYOUTS: [(Layout, &str); 5] = [
    (Layout::Table, "Bảng"),
    (Layout::List, "Danh sách"),
    (Layout::Gallery, "Thẻ"),
    (Layout::Kanban, "Kanban"),
    (Layout::Calendar, "Lịch"),
];

pub fn view_page(file: String) -> impl IntoElement {
    let store = store();
    let def = {
        let file = file.clone();
        computed(move || {
            store
                .views
                .with(|v| v.iter().find(|(f, _)| *f == file).map(|(_, d)| d.clone()))
        })
    };
    let records = signal(Vec::<Record>::new());
    effect(move || {
        // Again after a save, so a change made in the editor shows here.
        store.save_state.with(|_| ());
        let Some(Ok(d)) = def.get() else { return };
        spawn(async move {
            let r = store.records(d).await;
            records.set(r);
        });
    });
    let layout = move || {
        def.with(|d| {
            d.as_ref()
                .and_then(|d| d.as_ref().ok())
                .map(|d| d.layout)
                .unwrap_or_default()
        })
    };
    let title = move || {
        def.with(|d| {
            SharedString::from(
                d.as_ref()
                    .and_then(|d| d.as_ref().ok())
                    .map(|d| d.name.clone())
                    .unwrap_or_default(),
            )
        })
    };
    let set_layout = {
        let file = file.clone();
        move |l: Layout| {
            if let Some(Ok(mut d)) = def.get_untracked() {
                d.layout = l;
                store.save_view(file.clone(), d);
            }
        }
    };
    let error = move || def.with(|d| d.as_ref().and_then(|d| d.as_ref().err().cloned()));
    view()
        .flex_1()
        .bg(move || theme().background)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .px_6()
                .py_2()
                .child(ui::title(title).flex_1())
                .child(ui::muted(move || {
                    SharedString::from(format!("{} note", records.with(Vec::len)))
                }))
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .role(AccessibilityRole::Radiogroup)
                        .children(LAYOUTS.map(|(l, label)| {
                            let set = set_layout.clone();
                            ui::btn(label, Variant::Ghost, Size::Sm, move || set(l))
                                .selected(move || layout() == l)
                                .style_with(move |s| {
                                    if layout() == l {
                                        s.bg(theme().secondary)
                                    } else {
                                        s
                                    }
                                })
                        })),
                ),
        )
        .child(when(
            move || error().is_some(),
            move || {
                let file = file.clone();
                ui::banner(
                    move || {
                        SharedString::from(format!(
                            "Tệp view {file} không đọc được, Corvi không sửa nó: {}",
                            error().unwrap_or_default()
                        ))
                    },
                    true,
                )
            },
        ))
        .child(dynamic(move || {
            let Some(Ok(d)) = def.get() else {
                return view().into_element();
            };
            match d.layout {
                Layout::Table => table(d, records).into_element(),
                Layout::List | Layout::Gallery => cards(d, records).into_element(),
                Layout::Kanban => kanban(d, records).into_element(),
                Layout::Calendar => calendar(d, records).into_element(),
            }
        }))
}

/// Sets `key` of the note at `path` and updates the shown record at once.
fn set_field(
    records: Signal<Vec<Record>>,
    path: String,
    key: String,
    value: Option<String>,
    as_date: bool,
) {
    let store = store();
    store.spawn(async move {
        let v = match &value {
            None => Value::Null,
            Some(s) if as_date => Value::Date(s.clone()),
            Some(s) => Value::Text(s.clone()),
        };
        if store
            .edit_file(path.clone(), FileEdit::Set(key.clone(), v))
            .await
        {
            records.update(|rs| {
                if let Some(r) = rs.iter_mut().find(|r| r.path == path) {
                    match value {
                        Some(v) => {
                            r.props
                                .insert(key, (if as_date { "date" } else { "text" }.into(), v));
                        }
                        None => {
                            r.props.remove(&key);
                        }
                    }
                }
            });
        }
    });
}

fn cell(label: impl IntoReactive<SharedString>, width: f32) -> Text {
    text(label)
        .w(px(width))
        .flex_shrink_0()
        .number_of_lines(1)
        .text_sm()
        .text_color(move || theme().foreground)
}

fn table(def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let columns = def.columns.clone();
    let head = view()
        .flex_row()
        .gap_3()
        .px_6()
        .py_2()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::muted("TÊN").w(px(260.0)))
        .children(
            columns
                .iter()
                .map(|c| ui::muted(SharedString::from(c.to_uppercase())).w(px(140.0))),
        );
    let cols = columns.clone();
    scroll().horizontal().flex_1().child(
        view()
            .flex_1()
            .min_w(px(300.0 + 152.0 * columns.len() as f32))
            .child(head)
            .child(
                list(
                    move || records.with(Vec::len),
                    move |at: Position| {
                        let rec = computed(move || records.with(|r| r.get(at.index()).cloned()));
                        let get = move |k: String| {
                            rec.with(|r| {
                                SharedString::from(
                                    r.as_ref().map(|r| r.get(&k).to_owned()).unwrap_or_default(),
                                )
                            })
                        };
                        ui::row(
                            || false,
                            move || {
                                store.open(rec.with(|r| {
                                    r.as_ref().map(|r| r.path.clone()).unwrap_or_default()
                                }))
                            },
                        )
                        .gap_3()
                        .mx_4()
                        .rounded_none()
                        .child(
                            cell(move || get("title".into()), 260.0)
                                .font_weight(FontWeight::MEDIUM),
                        )
                        .children(
                            cols.iter()
                                .cloned()
                                .map(|c| cell(move || get(c.clone()), 140.0)),
                        )
                    },
                )
                .keys(move || {
                    records.with(|r| r.iter().map(|r| r.path.clone()).collect::<Vec<_>>())
                })
                .estimated_item_size(px(32.0))
                .empty(ui::empty("Không có note nào khớp view này."))
                .flex_1(),
            ),
    )
}

fn cards(def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let gallery = def.layout == Layout::Gallery;
    let first = def
        .columns
        .first()
        .cloned()
        .unwrap_or_else(|| "path".into());
    let l = list(
        move || records.with(Vec::len),
        move |at: Position| {
            let rec = computed(move || records.with(|r| r.get(at.index()).cloned()));
            let first = first.clone();
            let b = ui::row(
                || false,
                move || {
                    store.open(rec.with(|r| r.as_ref().map(|r| r.path.clone()).unwrap_or_default()))
                },
            )
            .flex_col()
            .items_start()
            .gap_1()
            .p_3()
            .m_1()
            .child(ui::row_label(move || {
                SharedString::from(
                    rec.with(|r| r.as_ref().map(|r| r.title.clone()).unwrap_or_default()),
                )
            }))
            .child(ui::muted(move || {
                SharedString::from(rec.with(|r| {
                    r.as_ref()
                        .map(|r| r.get(&first).to_owned())
                        .unwrap_or_default()
                }))
            }));
            if gallery {
                b.border_1()
                    .border_color(move || theme().border)
                    .min_h(px(96.0))
            } else {
                b
            }
        },
    )
    .keys(move || records.with(|r| r.iter().map(|r| r.path.clone()).collect::<Vec<_>>()))
    .estimated_item_size(px(if gallery { 104.0 } else { 56.0 }))
    .content_padding(px(12.0))
    .empty(ui::empty("Không có note nào khớp view này."))
    .flex_1();
    if gallery {
        l.columns(if window().width.0 >= 900.0 { 3 } else { 2 })
    } else {
        l
    }
}

/// Columns by `group_by` (default `status`); a card's menu moves it.
fn kanban(def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let key = def.group_by.clone().unwrap_or_else(|| "status".into());
    let d = def.clone();
    let groups = computed(move || {
        records.with(|r| {
            views::group(&d, r)
                .into_iter()
                .map(|(g, rs)| (g, rs.into_iter().cloned().collect::<Vec<_>>()))
                .collect::<Vec<_>>()
        })
    });
    let names =
        computed(move || groups.with(|g| g.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>()));
    scroll()
        .horizontal()
        .flex_1()
        .child(view().flex_row().gap_3().p_4().items_start().child(each(
            move || names.get(),
            |n| n.clone(),
            move |name, _| {
                let key = key.clone();
                let cards = computed(move || {
                    groups.with(|g| {
                        g.iter()
                            .find(|(n, _)| *n == name.get())
                            .map(|(_, r)| r.clone())
                            .unwrap_or_default()
                    })
                });
                let heading = move || {
                    SharedString::from(name.with(|n| {
                        if n.is_empty() {
                            "(trống)".to_owned()
                        } else {
                            n.clone()
                        }
                    }))
                };
                view()
                    .w(px(260.0))
                    .flex_shrink_0()
                    .p_2()
                    .gap_2()
                    .rounded_lg()
                    .bg(move || theme().muted)
                    .label(heading)
                    .child(
                        view()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .px_1()
                            .child(
                                text(heading)
                                    .flex_1()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(ui::badge(move || {
                                SharedString::from(cards.with(Vec::len).to_string())
                            })),
                    )
                    .child(each(
                        move || cards.get(),
                        |r| r.path.clone(),
                        move |r, _| {
                            let key = key.clone();
                            let key2 = key.clone();
                            let targets = move || {
                                names.with(|n| {
                                    n.iter()
                                        .filter(|g| r.with(|r| r.get(&key2) != g.as_str()))
                                        .cloned()
                                        .collect::<Vec<_>>()
                                })
                            };
                            view()
                                .p_3()
                                .gap_1()
                                .rounded(move || theme().radius)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .child(
                                    ui::row(
                                        || false,
                                        move || store.open(r.with(|r| r.path.clone())),
                                    )
                                    .px_0()
                                    .child(ui::row_label(
                                        move || SharedString::from(r.with(|r| r.title.clone())),
                                    )),
                                )
                                .child(when(
                                    move || r.with(|r| !r.get("due").is_empty()),
                                    move || {
                                        ui::muted(move || {
                                            SharedString::from(format!(
                                                "📅 {}",
                                                r.with(|r| r.get("due").to_owned())
                                            ))
                                        })
                                    },
                                ))
                                .child(
                                    menu()
                                        .offset(px(4.0))
                                        .popup_style(|s| {
                                            s.p_1()
                                                .rounded_lg()
                                                .bg(move || theme().popover)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .shadow_md()
                                        })
                                        .trigger(ui::muted("Chuyển sang… ▾").py_1())
                                        .child(each(
                                            targets,
                                            |g| g.clone(),
                                            move |g, _| {
                                                let key = key.clone();
                                                menu_item()
                                                    .on_select(move || {
                                                        let v = g.get();
                                                        set_field(
                                                            records,
                                                            r.with(|r| r.path.clone()),
                                                            key.clone(),
                                                            (!v.is_empty()).then_some(v),
                                                            false,
                                                        );
                                                    })
                                                    .px_3()
                                                    .py_1p5()
                                                    .rounded_md()
                                                    .hover(|s| s.bg(move || theme().accent))
                                                    .focus(|s| s.bg(move || theme().accent))
                                                    .child(
                                                        text(move || {
                                                            SharedString::from(g.with(|g| {
                                                                if g.is_empty() {
                                                                    "(trống)".to_owned()
                                                                } else {
                                                                    g.clone()
                                                                }
                                                            }))
                                                        })
                                                        .text_sm(),
                                                    )
                                            },
                                        )),
                                )
                        },
                    ))
            },
        )))
}

/// A month grid by `date_field` (default `due`); a card's menu moves its date.
fn calendar(def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let field = def.date_field.clone().unwrap_or_else(|| "due".into());
    let today = chrono::Local::now().date_naive();
    let month = signal(NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today));
    let f = field.clone();
    let undated = computed(move || {
        records.with(|r| {
            r.iter()
                .filter(|r| NaiveDate::parse_from_str(r.get(&f), "%Y-%m-%d").is_err())
                .count()
        })
    });
    let shift = move |n: i32| {
        month.update(|m| {
            let total = m.year() * 12 + m.month0() as i32 + n;
            *m = NaiveDate::from_ymd_opt(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1)
                .unwrap_or(*m);
        })
    };
    let days = move || {
        let first = month.get();
        let start = first - Days::days(first.weekday().num_days_from_monday() as i64);
        (0..42).map(|i| start + Days::days(i)).collect::<Vec<_>>()
    };
    view()
        .flex_1()
        .px_4()
        .pb_4()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::icon_btn("‹", "Tháng trước", move || shift(-1)))
                .child(
                    text(move || SharedString::from(month.get().format("Tháng %m/%Y").to_string()))
                        .font_weight(FontWeight::SEMIBOLD)
                        .w(px(120.0))
                        .text_center(),
                )
                .child(ui::icon_btn("›", "Tháng sau", move || shift(1)))
                .child(ui::btn("Hôm nay", Variant::Ghost, Size::Sm, move || {
                    month.set(
                        NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today),
                    )
                }))
                .child(view().flex_1())
                .child(ui::muted(move || {
                    SharedString::from(format!(
                        "{} note chưa có “{}”",
                        undated.get(),
                        field.clone()
                    ))
                })),
        )
        .child(view().flex_row().children(
            ["T2", "T3", "T4", "T5", "T6", "T7", "CN"].map(|d| ui::muted(d).flex_1().text_center()),
        ))
        .child(
            scroll()
                .flex_1()
                .child(view().flex_row().flex_wrap().child(each(
                    days,
                    |d| *d,
                    move |day, _| {
                        let field = def.date_field.clone().unwrap_or_else(|| "due".into());
                        let f2 = field.clone();
                        let items = computed(move || {
                            let d = day.get().format("%Y-%m-%d").to_string();
                            records.with(|r| {
                                r.iter()
                                    .filter(|r| r.get(&f2) == d)
                                    .cloned()
                                    .collect::<Vec<_>>()
                            })
                        });
                        let in_month = move || day.get().month() == month.get().month();
                        view()
                            .w(percentage(1.0 / 7.0))
                            .min_h(px(96.0))
                            .p_1()
                            .gap_1()
                            .border_1()
                            .border_color(move || theme().border)
                            .style_with(move |s| {
                                if day.get() == today {
                                    s.bg(theme().accent)
                                } else {
                                    s
                                }
                            })
                            .child(
                                text(move || SharedString::from(day.get().day().to_string()))
                                    .text_xs()
                                    .tabular_nums()
                                    .text_color(move || {
                                        if in_month() {
                                            theme().foreground
                                        } else {
                                            theme().muted_foreground
                                        }
                                    }),
                            )
                            .child(each(
                                move || items.get(),
                                |r| r.path.clone(),
                                move |r, _| {
                                    let field = stored(field.clone());
                                    let move_by = move |n: i64| {
                                        let to = (day.get() + Days::days(n))
                                            .format("%Y-%m-%d")
                                            .to_string();
                                        set_field(
                                            records,
                                            r.with(|r| r.path.clone()),
                                            field.get(),
                                            Some(to),
                                            true,
                                        );
                                    };
                                    menu()
                                        .offset(px(4.0))
                                        .popup_style(|s| {
                                            s.p_1()
                                                .rounded_lg()
                                                .bg(move || theme().popover)
                                                .border_1()
                                                .border_color(move || theme().border)
                                                .shadow_md()
                                        })
                                        .trigger(
                                            text(move || {
                                                SharedString::from(r.with(|r| r.title.clone()))
                                            })
                                            .number_of_lines(1)
                                            .text_xs()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(move || theme().primary.opacity(0.14))
                                            .text_color(move || theme().foreground),
                                        )
                                        .child(item("Mở note", move || {
                                            store.open(r.with(|r| r.path.clone()))
                                        }))
                                        .child(item("Dời sang hôm sau", move || move_by(1)))
                                        .child(item("Dời về hôm trước", move || {
                                            move_by(-1)
                                        }))
                                        .child(item("Dời 1 tuần", move || move_by(7)))
                                        .child(item("Bỏ ngày", move || {
                                            set_field(
                                                records,
                                                r.with(|r| r.path.clone()),
                                                field.get(),
                                                None,
                                                true,
                                            )
                                        }))
                                },
                            ))
                    },
                ))),
        )
}

fn item(label: &'static str, on_select: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .px_3()
        .py_1p5()
        .rounded_md()
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .child(text(label).text_sm())
}
