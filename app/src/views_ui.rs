//! A saved view of notes: table, list, gallery, Kanban board or calendar.
//! Every edit here changes one YAML field of one note (`Store::edit_file`);
//! every change to the view itself (filters, columns, limits) is saved in
//! its own file (`update_view`).

use std::collections::BTreeSet;

use chrono::{Datelike, Duration as Days, NaiveDate};
use nsh_base::{menu, menu_item, theme};
use nsh_core::prelude::*;

use corvi_core::{
    md::{self, Value},
    views::{self, Filter, Layout, Op, Record, Sort, Span, ViewDef},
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

/// Kanban column width plus the gap between columns.
const KANBAN_STEP: f32 = 272.0;

/// Changes the view saved as `file`: shown at once, then written.
fn update_view(file: &str, f: impl FnOnce(&mut ViewDef)) {
    let store = store();
    let Some(Ok(mut d)) = store
        .views
        .with_untracked(|v| v.iter().find(|(n, _)| n == file).map(|(_, d)| d.clone()))
    else {
        return;
    };
    f(&mut d);
    store.views.update(|v| {
        if let Some(x) = v.iter_mut().find(|(n, _)| n == file) {
            x.1 = Ok(d.clone());
        }
    });
    store.save_view(file.to_owned(), d);
}

fn popup(m: nsh_base::MenuElement) -> nsh_base::MenuElement {
    m.offset(px(4.0)).popup_style(|s| {
        s.p_1()
            .rounded_lg()
            .bg(move || theme().popover)
            .border_1()
            .border_color(move || theme().border)
            .shadow_md()
    })
}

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
    let ok = move || def.with(|d| d.as_ref().and_then(|d| d.as_ref().ok()).cloned());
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
    // Property names in the vault: for columns, filters and covers.
    let keys = signal(Vec::<String>::new());
    spawn(async move {
        let k = store.property_keys().await;
        keys.set(k.into_iter().map(|(k, _, _)| k).collect());
    });
    let layout = move || ok().map(|d| d.layout).unwrap_or_default();
    let title = move || SharedString::from(ok().map(|d| d.name).unwrap_or_default());
    let error = move || def.with(|d| d.as_ref().and_then(|d| d.as_ref().err().cloned()));
    let f = stored(file.clone());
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
                            ui::btn(label, Variant::Ghost, Size::Sm, move || {
                                update_view(&f.get(), |d| d.layout = l)
                            })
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
                let file = f.get();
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
        .child(when(move || ok().is_some(), move || toolbar(f, def_of(def), keys)))
        .child(dynamic(move || {
            let Some(Ok(d)) = def.get() else {
                return view().into_element();
            };
            let file = f.get();
            match d.layout {
                Layout::Table => table(file, d, records).into_element(),
                Layout::List | Layout::Gallery => cards(d, records).into_element(),
                Layout::Kanban => kanban(file, d, records).into_element(),
                Layout::Calendar => calendar(file, d, records).into_element(),
            }
        }))
}

/// The view's definition, or the default while it is unreadable.
fn def_of(def: Memo<Option<Result<ViewDef, String>>>) -> Memo<ViewDef> {
    computed(move || def.with(|d| d.as_ref().and_then(|d| d.as_ref().ok()).cloned().unwrap_or_default()))
}

/// Filters, sorts, columns, cover, export and a new record.
fn toolbar(file: Stored<String>, def: Memo<ViewDef>, keys: Signal<Vec<String>>) -> impl IntoElement {
    let store = store();
    let adding = signal(false);
    let (fkey, fval) = (signal(String::new()), signal(String::new()));
    let fop = signal(Op::Is);
    let naming = signal(false);
    let new_title = signal(String::new());
    let add_filter = move || {
        let key = fkey.get_untracked().trim().to_owned();
        if key.is_empty() {
            return;
        }
        let (op, value) = (fop.get_untracked(), fval.get_untracked().trim().to_owned());
        update_view(&file.get(), |d| d.filters.push(Filter { key, op, value }));
        fkey.set(String::new());
        fval.set(String::new());
        adding.set(false);
    };
    let create = move || {
        let t = new_title.get_untracked().trim().to_owned();
        if t.is_empty() {
            return;
        }
        naming.set(false);
        new_title.set(String::new());
        store.new_record(def.get_untracked(), t);
    };
    let layout = move || def.with(|d| d.layout);
    let chip = |label: Box<dyn Fn() -> String>, remove_label: String, on_remove: Box<dyn Fn()>, on_press: Option<Box<dyn Fn()>>| {
        let body = text(move || SharedString::from(label())).text_xs();
        let body: AnyElement = match on_press {
            Some(p) => ui::row(|| false, p).px_1().child(body).into_element(),
            None => body.px_1().into_element(),
        };
        view()
            .flex_row()
            .items_center()
            .pl_1()
            .rounded(move || theme().radius)
            .bg(move || theme().muted)
            .child(body)
            .child(ui::icon_btn("×", remove_label, on_remove).size(px(22.0)))
    };
    let key_menu = move |trigger: &'static str, label: &'static str, pick: fn(&str, &str)| {
        popup(menu())
            .trigger(ui::btn(trigger, Variant::Ghost, Size::Sm, || {}).accessibility_label(label))
            .child(each(
                move || keys.get(),
                |k| k.clone(),
                move |k, _| {
                    item(move || k.get(), move || pick(&file.get(), &k.get()))
                },
            ))
    };
    view()
        .px_6()
        .pb_2()
        .gap_2()
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(each(
                    move || def.with(|d| d.filters.iter().cloned().enumerate().collect::<Vec<_>>()),
                    |(i, f)| format!("{i}:{}:{:?}:{}", f.key, f.op, f.value),
                    move |e, _| {
                        let (i, f) = e.get();
                        let label = format!(
                            "{} {}{}",
                            f.key,
                            views::op_label(f.op),
                            if views::needs_value(f.op) { format!(" {}", f.value) } else { String::new() }
                        );
                        chip(
                            Box::new(move || label.clone()),
                            format!("Bỏ lọc {}", f.key),
                            Box::new(move || update_view(&file.get(), |d| {
                                if i < d.filters.len() {
                                    d.filters.remove(i);
                                }
                            })),
                            None,
                        )
                    },
                ))
                .child(ui::btn("+ Lọc", Variant::Ghost, Size::Sm, move || adding.update(|a| *a = !*a)).selected(move || adding.get()))
                .child(each(
                    move || def.with(|d| d.sort.iter().cloned().enumerate().collect::<Vec<_>>()),
                    |(i, s)| format!("{i}:{}:{}", s.key, s.desc),
                    move |e, _| {
                        let (i, s) = e.get();
                        let label = format!("{} {}", if s.desc { "↓" } else { "↑" }, s.key);
                        chip(
                            Box::new(move || label.clone()),
                            format!("Bỏ sắp xếp {}", s.key),
                            Box::new(move || update_view(&file.get(), |d| {
                                if i < d.sort.len() {
                                    d.sort.remove(i);
                                }
                            })),
                            Some(Box::new(move || update_view(&file.get(), |d| {
                                if let Some(s) = d.sort.get_mut(i) {
                                    s.desc = !s.desc;
                                }
                            }))),
                        )
                    },
                ))
                .child(key_menu("+ Sắp xếp", "Thêm cột sắp xếp", |file, k| {
                    let k = k.to_owned();
                    update_view(file, |d| {
                        d.sort.retain(|s| s.key != k);
                        d.sort.push(Sort { key: k, desc: false });
                    })
                }))
                .child(view().flex_1())
                .child(when(move || layout() == Layout::Table, move || {
                    popup(menu())
                        .trigger(ui::btn("Cột ▾", Variant::Ghost, Size::Sm, || {}).accessibility_label("Chọn cột hiện"))
                        .child(each(
                            move || keys.get(),
                            |k| k.clone(),
                            move |k, _| {
                                let shown = move || def.with(|d| d.columns.contains(&k.get()));
                                item(
                                    move || format!("{} {}", if shown() { "✓" } else { "  " }, k.get()),
                                    move || {
                                        let k = k.get();
                                        update_view(&file.get(), |d| {
                                            if let Some(i) = d.columns.iter().position(|c| *c == k) {
                                                d.columns.remove(i);
                                            } else {
                                                d.columns.push(k);
                                            }
                                        })
                                    },
                                )
                            },
                        ))
                }))
                .child(when(move || layout() == Layout::Gallery, move || {
                    popup(menu())
                        .trigger(ui::btn(
                            move || SharedString::from(format!("Ảnh bìa: {} ▾", def.with(|d| d.cover.clone()).unwrap_or_else(|| "không".into()))),
                            Variant::Ghost,
                            Size::Sm,
                            || {},
                        ))
                        .child(item(|| "Không có ảnh bìa".to_owned(), move || update_view(&file.get(), |d| d.cover = None)))
                        .child(each(
                            move || keys.get(),
                            |k| k.clone(),
                            move |k, _| item(move || k.get(), move || update_view(&file.get(), |d| d.cover = Some(k.get()))),
                        ))
                }))
                .child(ui::btn("Xuất CSV", Variant::Ghost, Size::Sm, move || store.export_csv(def.get_untracked())))
                .child(
                    ui::btn("+ Note mới", Variant::Secondary, Size::Sm, move || naming.update(|n| *n = !*n))
                        .disabled(move || store.read_only.get()),
                ),
        )
        .child(when(move || naming.get(), move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    ui::field("Tên note mới", new_title)
                        .test_id("view-new-title")
                        .auto_focus(true)
                        .flex_1()
                        .on_submit(move |_: &str| create()),
                )
                .child(ui::muted(move || {
                    let props = def.with(|d| d.new_record_props());
                    SharedString::from(if props.is_empty() {
                        "Tạo trong thư mục của view.".to_owned()
                    } else {
                        let p: Vec<String> = props.iter().map(|(k, v)| format!("{k}: {v}")).collect();
                        format!("Tạo với {} để hiện trong view.", p.join(", "))
                    })
                }))
                .child(ui::btn("Tạo", Variant::Primary, Size::Sm, create))
        }))
        .child(when(move || adding.get(), move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(ui::field("Thuộc tính", fkey).test_id("filter-key").auto_focus(true).w(px(160.0)))
                .child(
                    popup(menu())
                        .trigger(ui::btn(move || SharedString::from(format!("{} ▾", views::op_label(fop.get()))), Variant::Outline, Size::Sm, || {}))
                        .children(views::OPS.map(|op| item(move || views::op_label(op).to_owned(), move || fop.set(op)))),
                )
                .child(when(move || views::needs_value(fop.get()), move || {
                    ui::field("Giá trị", fval).test_id("filter-value").w(px(160.0)).on_submit(move |_: &str| add_filter())
                }))
                .child(ui::btn("Thêm bộ lọc", Variant::Primary, Size::Sm, add_filter))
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

/// Writes what was typed into a table cell, read as the cell's kind, and
/// shows it at once. Text that does not fit the kind is refused with a notice.
fn commit_cell(records: Signal<Vec<Record>>, path: String, key: String, typed: String) {
    let store = store();
    let (kind, shown) = records.with_untracked(|rs| {
        rs.iter()
            .find(|r| r.path == path)
            .and_then(|r| r.props.get(&key).cloned())
            .unwrap_or_else(|| ("null".into(), String::new()))
    });
    if typed.trim() == shown {
        return;
    }
    let Some(value) = md::parse_input(&kind, &typed) else {
        store.say(
            format!("“{key}” cần {}: “{}” không hợp lệ.", crate::editor_pane::kind_name(&kind), typed.trim()),
            true,
        );
        return;
    };
    store.spawn(async move {
        let (kind, shown) = (value.kind().to_owned(), value.display());
        if store.edit_file(path.clone(), FileEdit::Set(key.clone(), value)).await {
            records.update(|rs| {
                if let Some(r) = rs.iter_mut().find(|r| r.path == path) {
                    r.props.insert(key, (kind, shown));
                }
            });
        }
    });
}

fn table(file: String, def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let file = stored(file);
    let columns = def.columns.clone();
    let widths: Vec<f32> = columns.iter().map(|c| def.width(c)).collect();
    let title_w = def.width("title");
    let full_w = 72.0 + title_w + widths.iter().map(|w| w + 12.0).sum::<f32>();
    // Typed but not yet written, by (path, column): cells are reused for
    // other rows, so a draft lives here and not in a cell.
    let drafts = signal(std::collections::HashMap::<(String, String), String>::new());
    let selected = signal(BTreeSet::<String>::new());
    let (bulk_key, bulk_value) = (signal(String::new()), signal(String::new()));
    let all = move || records.with(|r| !r.is_empty() && r.iter().all(|r| selected.with(|s| s.contains(&r.path))));
    let n = columns.len();
    let head = view()
        .flex_row()
        .items_center()
        .gap_3()
        .px_6()
        .py_1()
        .border_b_1()
        .border_color(move || theme().border)
        .child(ui::check(all, "Chọn mọi hàng", move || {
            if all() {
                selected.set(BTreeSet::new());
            } else {
                selected.set(records.with(|r| r.iter().map(|r| r.path.clone()).collect()));
            }
        }))
        // px_2: where a cell's own text starts.
        .child(ui::muted("TÊN").w(px(title_w)).px_2())
        .children(columns.iter().enumerate().map(|(i, c)| {
            let key = stored(c.clone());
            let width = widths[i];
            let mv = move |by: isize| {
                update_view(&file.get(), |d| {
                    let j = i as isize + by;
                    if j >= 0 && (j as usize) < d.columns.len() && i < d.columns.len() {
                        d.columns.swap(i, j as usize);
                    }
                })
            };
            let resize = move |by: f32| {
                update_view(&file.get(), |d| {
                    let w = (d.width(&key.get()) + by).clamp(80.0, 480.0);
                    d.widths.insert(key.get(), w);
                })
            };
            popup(menu())
                .trigger(
                    ui::row(|| false, || {})
                        .w(px(width))
                        .accessibility_label(format!("Cột {c}"))
                        .child(ui::muted(SharedString::from(format!("{} ▾", c.to_uppercase()))).number_of_lines(1)),
                )
                .child(item(|| "Sắp xếp tăng".to_owned(), move || update_view(&file.get(), |d| d.sort = vec![Sort { key: key.get(), desc: false }])))
                .child(item(|| "Sắp xếp giảm".to_owned(), move || update_view(&file.get(), |d| d.sort = vec![Sort { key: key.get(), desc: true }])))
                .child(item(|| "Sang trái".to_owned(), move || mv(-1)))
                .child(item(|| "Sang phải".to_owned(), move || mv(1)))
                .child(item(|| "Rộng hơn".to_owned(), move || resize(40.0)))
                .child(item(|| "Hẹp hơn".to_owned(), move || resize(-40.0)))
                .child(item(|| "Ẩn cột".to_owned(), move || update_view(&file.get(), |d| d.columns.retain(|c| *c != key.get()))))
        }));
    let foot = {
        let cols = columns.clone();
        view()
            .flex_row()
            .gap_3()
            .px_6()
            .py_2()
            .border_t_1()
            .border_color(move || theme().border)
            .child(view().w(px(28.0)))
            .child(ui::muted("TỔNG").w(px(title_w)).px_2())
            .children((0..n).map(|i| {
                let cols = cols.clone();
                ui::muted(move || {
                    SharedString::from(match records.with(|r| views::totals(&cols, r))[i] {
                        views::Total::Sum(n) => format!("Tổng {}", md::Value::Number(n).display()),
                        views::Total::Filled(0) => String::new(),
                        views::Total::Filled(n) => format!("{n} có giá trị"),
                    })
                })
                .w(px(widths[i]))
                .px_2()
                .number_of_lines(1)
            }))
    };
    let bulk = move || {
        let key = bulk_key.get_untracked().trim().to_owned();
        if !md::is_key(&key) {
            store.say(format!("“{key}” không dùng được làm tên thuộc tính."), true);
            return;
        }
        let paths: Vec<String> = selected.get_untracked().into_iter().collect();
        let typed = bulk_value.get_untracked();
        store.spawn(async move {
            let mut done = 0;
            for p in &paths {
                let kind = records.with_untracked(|rs| {
                    rs.iter().find(|r| r.path == *p).and_then(|r| r.props.get(&key).map(|(k, _)| k.clone()))
                });
                let Some(value) = md::parse_input(kind.as_deref().unwrap_or("null"), &typed) else {
                    store.say(format!("“{key}” cần {}: “{}” không hợp lệ.", crate::editor_pane::kind_name(kind.as_deref().unwrap_or("text")), typed.trim()), true);
                    continue;
                };
                let (k, shown) = (value.kind().to_owned(), value.display());
                if store.edit_file(p.clone(), FileEdit::Set(key.clone(), value)).await {
                    done += 1;
                    records.update(|rs| {
                        if let Some(r) = rs.iter_mut().find(|r| r.path == *p) {
                            r.props.insert(key.clone(), (k.clone(), shown.clone()));
                        }
                    });
                }
            }
            store.say(format!("Đã đặt “{key}” cho {done} note."), false);
            selected.set(BTreeSet::new());
        });
    };
    let cols = columns.clone();
    view()
        .flex_1()
        .child(when(move || selected.with(|s| !s.is_empty()), move || {
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .mx_6()
                .mb_2()
                .px_3()
                .py_1p5()
                .rounded(move || theme().radius)
                .bg(move || theme().accent)
                .child(text(move || SharedString::from(format!("{} đã chọn", selected.with(BTreeSet::len)))).text_sm().font_weight(FontWeight::MEDIUM))
                .child(ui::field("Thuộc tính", bulk_key).test_id("bulk-key").w(px(140.0)))
                .child(ui::field("Giá trị (trống = null)", bulk_value).test_id("bulk-value").w(px(180.0)).on_submit(move |_: &str| bulk()))
                .child(ui::btn("Đặt cho các note đã chọn", Variant::Primary, Size::Sm, bulk).disabled(move || store.read_only.get()))
                .child(view().flex_1())
                .child(ui::btn("Bỏ chọn", Variant::Ghost, Size::Sm, move || selected.set(BTreeSet::new())))
        }))
        .child(
            scroll().horizontal().flex_1().child(
                view()
                    .flex_1()
                    .min_w(px(full_w + 48.0))
                    .child(head)
                    .child(
                        list(
                            move || records.with(Vec::len),
                            move |at: Position| {
                                let rec = computed(move || records.with(|r| r.get(at.index()).cloned()));
                                let path = move || rec.with(|r| r.as_ref().map(|r| r.path.clone()).unwrap_or_default());
                                let get = move |k: &str| {
                                    rec.with(|r| r.as_ref().map(|r| r.get(k).to_owned()).unwrap_or_default())
                                };
                                let on = move || selected.with(|s| s.contains(&path()));
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_3()
                                    .mx_4()
                                    .px_2()
                                    .min_h(px(32.0))
                                    .rounded(move || theme().radius)
                                    .style_with(move |s| if on() { s.bg(theme().accent.opacity(0.6)) } else { s })
                                    .child(ui::check(on, "Chọn hàng", move || {
                                        let p = path();
                                        selected.update(|s| {
                                            if !s.remove(&p) {
                                                s.insert(p);
                                            }
                                        })
                                    }))
                                    .child(
                                        ui::row(|| false, move || store.open(path()))
                                            .w(px(title_w))
                                            .flex_shrink_0()
                                            .child(
                                                ui::row_label(move || SharedString::from(get("title")))
                                                    .font_weight(FontWeight::MEDIUM),
                                            ),
                                    )
                                    .children(cols.iter().enumerate().map(|(i, c)| {
                                        let raw = {
                                            let c = c.clone();
                                            move || rec.with(|r| r.as_ref().and_then(|r| r.props.get(&c)).is_some_and(|(k, _)| k == "raw"))
                                        };
                                        let c = stored(c.clone());
                                        ui::cell_field(move || {
                                            drafts
                                                .with(|d| d.get(&(path(), c.get())).cloned())
                                                .unwrap_or_else(|| get(&c.get()))
                                        })
                                        .w(px(widths[i]))
                                        .flex_shrink_0()
                                        .disabled(move || store.read_only.get() || raw())
                                        .on_change(move |t: &str| {
                                            drafts.update(|d| {
                                                d.insert((path(), c.get()), t.to_owned());
                                            })
                                        })
                                        .on_submit(move |t: &str| {
                                            drafts.update(|d| {
                                                d.remove(&(path(), c.get()));
                                            });
                                            commit_cell(records, path(), c.get(), t.to_owned());
                                        })
                                        .on_blur(move || {
                                            let key = (path(), c.get());
                                            let typed = drafts.with_untracked(|d| d.get(&key).cloned());
                                            if let Some(t) = typed {
                                                drafts.update(|d| {
                                                    d.remove(&key);
                                                });
                                                commit_cell(records, key.0, key.1, t);
                                            }
                                        })
                                    }))
                            },
                        )
                        .keys(move || {
                            records.with(|r| r.iter().map(|r| r.path.clone()).collect::<Vec<_>>())
                        })
                        .estimated_item_size(px(36.0))
                        .empty(ui::empty("Không có note nào khớp view này."))
                        .flex_1(),
                    )
                    .child(foot),
            ),
        )
}

/// A vault path, `[[link]]` or URL in a property, as an image source.
fn cover_src(value: &str) -> Option<String> {
    let v = value.trim().trim_start_matches('!').trim_start_matches("[[").trim_end_matches("]]");
    let v = v.split('|').next().unwrap_or(v).trim();
    if v.is_empty() {
        return None;
    }
    if v.starts_with("http://") || v.starts_with("https://") {
        return Some(v.to_owned());
    }
    let root = store().vault_root.get_untracked()?;
    let direct = root.join(v);
    Some(if direct.exists() { direct } else { root.join("attachments").join(v) }.to_string_lossy().into_owned())
}

fn cards(def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let gallery = def.layout == Layout::Gallery;
    let cover = stored(def.cover.clone().filter(|_| gallery));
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
            let src = move || {
                cover
                    .get()
                    .and_then(|c| rec.with(|r| r.as_ref().map(|r| r.get(&c).to_owned())))
                    .and_then(|v| cover_src(&v))
            };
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
            .child(when(move || src().is_some(), move || {
                // A cell scrolled away is reused for another row: its image
                // source changes, which drops the load in flight.
                image(move || SharedString::from(src().unwrap_or_default()))
                    .w_full()
                    .h(px(120.0))
                    .rounded(move || theme().radius)
                    .bg(move || theme().muted)
                    .fade_duration(150.0)
                    .accessible(false)
            }))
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
    .estimated_item_size(px(if gallery { if def.cover.is_some() { 230.0 } else { 104.0 } } else { 56.0 }))
    .content_padding(px(12.0))
    .empty(ui::empty("Không có note nào khớp view này."))
    .flex_1();
    if gallery {
        l.columns(if window().width.0 >= 900.0 { 3 } else { 2 })
    } else {
        l
    }
}

/// Columns by `group_by` (default `status`). A card moves by dragging it
/// to another column, or with its menu; a column may have a card limit.
fn kanban(file: String, def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let file = stored(file);
    let key = def.group_by.clone().unwrap_or_else(|| "status".into());
    let limits = stored(def.limits.clone());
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
    let dragging = signal(None::<String>);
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
                let limit = move || limits.with(|l| l.get(&name.get()).copied());
                let over = move || limit().is_some_and(|l| cards.with(Vec::len) > l);
                let heading = move || {
                    SharedString::from(name.with(|n| {
                        if n.is_empty() {
                            "(trống)".to_owned()
                        } else {
                            n.clone()
                        }
                    }))
                };
                let set_limit = move |l: Option<usize>| {
                    update_view(&file.get(), |d| match l {
                        Some(l) => {
                            d.limits.insert(name.get(), l);
                        }
                        None => {
                            d.limits.remove(&name.get());
                        }
                    })
                };
                view()
                    .w(px(260.0))
                    .flex_shrink_0()
                    .p_2()
                    .gap_2()
                    .rounded_lg()
                    .bg(move || theme().muted)
                    .border_1()
                    .border_color(move || if over() { theme().destructive } else { theme().muted })
                    .transition_colors()
                    .duration(ui::motion::FAST)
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
                                SharedString::from(match limit() {
                                    Some(l) => format!("{}/{l}", cards.with(Vec::len)),
                                    None => cards.with(Vec::len).to_string(),
                                })
                            }).style_with(move |s| if over() { s.bg(theme().destructive.opacity(0.18)) } else { s }))
                            .child(
                                popup(menu())
                                    .trigger(ui::muted("⋯").px_1().label("Giới hạn cột"))
                                    .child(item(|| "Giới hạn 3 thẻ".to_owned(), move || set_limit(Some(3))))
                                    .child(item(|| "Giới hạn 5 thẻ".to_owned(), move || set_limit(Some(5))))
                                    .child(item(|| "Giới hạn 10 thẻ".to_owned(), move || set_limit(Some(10))))
                                    .child(item(|| "Bỏ giới hạn".to_owned(), move || set_limit(None))),
                            ),
                    )
                    .child(when(over, move || {
                        ui::muted(move || SharedString::from(format!("Quá giới hạn {} thẻ", limit().unwrap_or(0))))
                            .px_1()
                            .text_color(move || theme().destructive)
                    }))
                    .child(each(
                        move || cards.get(),
                        |r| r.path.clone(),
                        move |r, _| {
                            let key = key.clone();
                            let key2 = key.clone();
                            let key3 = key.clone();
                            let targets = move || {
                                names.with(|n| {
                                    n.iter()
                                        .filter(|g| r.with(|r| r.get(&key2) != g.as_str()))
                                        .cloned()
                                        .collect::<Vec<_>>()
                                })
                            };
                            let (x, y) = (animated_value(0.0), animated_value(0.0));
                            let (x2, y2) = (x, y);
                            let lifted = move || dragging.with(|d| d.as_deref() == Some(r.with(|r| r.path.clone()).as_str()));
                            view()
                                .p_3()
                                .gap_1()
                                .rounded(move || theme().radius)
                                .bg(move || theme().card)
                                .border_1()
                                .border_color(move || theme().border)
                                .z_index(move || if lifted() { 10 } else { 0 })
                                .style_with(move |s| if lifted() { s.shadow_lg().opacity(0.92) } else { s })
                                .pan_values(Some(&x), Some(&y))
                                .bind_translate_x(&x)
                                .bind_translate_y(&y)
                                .pan_enabled(move || !store.read_only.get())
                                .on_pan_start(move |_: &PanEvent| dragging.set(Some(r.with(|r| r.path.clone()))))
                                .on_pan_end(move |e: &PanEvent| {
                                    dragging.set(None);
                                    x2.set(0.0);
                                    y2.set(0.0);
                                    if e.cancelled {
                                        return;
                                    }
                                    let by = (e.translation.x.0 / KANBAN_STEP).round() as isize;
                                    let from = names.with(|n| n.iter().position(|g| *g == name.get_untracked()));
                                    let to = from.and_then(|i| names.with(|n| n.get((i as isize + by).max(0) as usize).cloned()));
                                    if let Some(g) = to.filter(|g| *g != name.get_untracked()) {
                                        set_field(
                                            records,
                                            r.with(|r| r.path.clone()),
                                            key3.clone(),
                                            (!g.is_empty()).then_some(g),
                                            false,
                                        );
                                    }
                                })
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
                                    popup(menu())
                                        .trigger(ui::muted("Chuyển sang… ▾").py_1())
                                        .child(each(
                                            targets,
                                            |g| g.clone(),
                                            move |g, _| {
                                                let key = key.clone();
                                                item(
                                                    move || g.with(|g| if g.is_empty() { "(trống)".to_owned() } else { g.clone() }),
                                                    move || {
                                                        let v = g.get();
                                                        set_field(
                                                            records,
                                                            r.with(|r| r.path.clone()),
                                                            key.clone(),
                                                            (!v.is_empty()).then_some(v),
                                                            false,
                                                        );
                                                    },
                                                )
                                            },
                                        )),
                                )
                        },
                    ))
            },
        )))
}

/// A month, week or day by `date_field` (default `due`). A card moves to
/// another day by dragging it, or with its menu.
fn calendar(file: String, def: ViewDef, records: Signal<Vec<Record>>) -> impl IntoElement {
    let store = store();
    let file = stored(file);
    let span = def.span;
    let field = def.date_field.clone().unwrap_or_else(|| "due".into());
    let today = chrono::Local::now().date_naive();
    let anchor = signal(today);
    let grid = signal((0.0_f32, 0.0_f32));
    let f = field.clone();
    let undated = computed(move || {
        records.with(|r| {
            r.iter()
                .filter(|r| NaiveDate::parse_from_str(r.get(&f), "%Y-%m-%d").is_err())
                .count()
        })
    });
    let shift = move |n: i32| {
        anchor.update(|a| {
            *a = match span {
                Span::Month => {
                    let total = a.year() * 12 + a.month0() as i32 + n;
                    NaiveDate::from_ymd_opt(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1).unwrap_or(*a)
                }
                Span::Week => *a + Days::days(7 * n as i64),
                Span::Day => *a + Days::days(n as i64),
            }
        })
    };
    let days = move || {
        let a = anchor.get();
        match span {
            Span::Month => {
                let first = NaiveDate::from_ymd_opt(a.year(), a.month(), 1).unwrap_or(a);
                let start = first - Days::days(first.weekday().num_days_from_monday() as i64);
                (0..42).map(|i| start + Days::days(i)).collect::<Vec<_>>()
            }
            Span::Week => {
                let start = a - Days::days(a.weekday().num_days_from_monday() as i64);
                (0..7).map(|i| start + Days::days(i)).collect()
            }
            Span::Day => vec![a],
        }
    };
    let heading = move || {
        let a = anchor.get();
        SharedString::from(match span {
            Span::Month => a.format("Tháng %m/%Y").to_string(),
            Span::Week => {
                let start = a - Days::days(a.weekday().num_days_from_monday() as i64);
                format!("{} – {}", start.format("%d/%m"), (start + Days::days(6)).format("%d/%m/%Y"))
            }
            Span::Day => a.format("%d/%m/%Y").to_string(),
        })
    };
    let (prev, next) = match span {
        Span::Month => ("Tháng trước", "Tháng sau"),
        Span::Week => ("Tuần trước", "Tuần sau"),
        Span::Day => ("Hôm trước", "Hôm sau"),
    };
    let (cols, rows) = match span {
        Span::Month => (7.0, 6.0),
        Span::Week => (7.0, 1.0),
        Span::Day => (1.0, 1.0),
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
                .child(ui::icon_btn("‹", prev, move || shift(-1)))
                .child(
                    text(heading)
                        .font_weight(FontWeight::SEMIBOLD)
                        .w(px(150.0))
                        .text_center(),
                )
                .child(ui::icon_btn("›", next, move || shift(1)))
                .child(ui::btn("Hôm nay", Variant::Ghost, Size::Sm, move || anchor.set(today)))
                .child(
                    view()
                        .flex_row()
                        .gap_1()
                        .role(AccessibilityRole::Radiogroup)
                        .children([(Span::Month, "Tháng"), (Span::Week, "Tuần"), (Span::Day, "Ngày")].map(|(s, label)| {
                            ui::btn(label, Variant::Ghost, Size::Sm, move || update_view(&file.get(), |d| d.span = s))
                                .selected(span == s)
                                .style_with(move |st| if span == s { st.bg(theme().secondary) } else { st })
                        })),
                )
                .child(view().flex_1())
                .child(ui::muted(move || {
                    SharedString::from(format!(
                        "{} note chưa có “{}”",
                        undated.get(),
                        field.clone()
                    ))
                })),
        )
        .child(when(move || span != Span::Day, || {
            view().flex_row().children(
                ["T2", "T3", "T4", "T5", "T6", "T7", "CN"].map(|d| ui::muted(d).flex_1().text_center()),
            )
        }))
        .child(
            scroll()
                .flex_1()
                .child(view().flex_row().flex_wrap().on_layout(move |b: &Bounds<Points>| grid.set((b.size.width.0, b.size.height.0))).child(each(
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
                        let in_month = move || span != Span::Month || day.get().month() == anchor.get().month();
                        view()
                            .w(percentage(1.0 / cols))
                            .min_h(px(match span {
                                Span::Month => 96.0,
                                Span::Week => 360.0,
                                Span::Day => 420.0,
                            }))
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
                                    let (x, y) = (animated_value(0.0), animated_value(0.0));
                                    let (x2, y2) = (x, y);
                                    view()
                                        .pan_values(Some(&x), Some(&y))
                                        .bind_translate_x(&x)
                                        .bind_translate_y(&y)
                                        .pan_enabled(move || !store.read_only.get() && span != Span::Day)
                                        .on_pan_end(move |e: &PanEvent| {
                                            x2.set(0.0);
                                            y2.set(0.0);
                                            let (w, h) = grid.get_untracked();
                                            if e.cancelled || w <= 0.0 {
                                                return;
                                            }
                                            let dx = (e.translation.x.0 / (w / cols)).round() as i64;
                                            let dy = (e.translation.y.0 / (h / rows).max(1.0)).round() as i64;
                                            let by = dx + 7 * dy;
                                            if by != 0 {
                                                move_by(by);
                                            }
                                        })
                                        .child(
                                            popup(menu())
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
                                                .child(item(|| "Mở note".to_owned(), move || {
                                                    store.open(r.with(|r| r.path.clone()))
                                                }))
                                                .child(item(|| "Dời sang hôm sau".to_owned(), move || move_by(1)))
                                                .child(item(|| "Dời về hôm trước".to_owned(), move || move_by(-1)))
                                                .child(item(|| "Dời 1 tuần".to_owned(), move || move_by(7)))
                                                .child(item(|| "Bỏ ngày".to_owned(), move || {
                                                    set_field(
                                                        records,
                                                        r.with(|r| r.path.clone()),
                                                        field.get(),
                                                        None,
                                                        true,
                                                    )
                                                })),
                                        )
                                },
                            ))
                    },
                ))),
        )
}

fn item(label: impl Fn() -> String + 'static, on_select: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .on_select(on_select)
        .px_3()
        .py_1p5()
        .rounded_md()
        .hover(|s| s.bg(move || theme().accent))
        .focus(|s| s.bg(move || theme().accent))
        .child(text(move || SharedString::from(label())).text_sm())
}
