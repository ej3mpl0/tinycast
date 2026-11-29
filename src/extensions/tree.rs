//! The runtime's render tree (`{id, type, props, children}` JSON) read into the shapes the palette
//! draws: List, Grid, Detail, Form and MenuBarExtra, with their ActionPanels.

use crate::features::catalog::IconSpec;
use crate::ui::model::Chord;
use eframe::egui::Key;
use serde_json::Value;
use std::path::Path;

fn s(props: &Value, key: &str) -> Option<String> {
    match props.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn b(props: &Value, key: &str) -> Option<bool> {
    props.get(key)?.as_bool()
}

/// A `{"$fn": "<id>"}` handle.
pub fn handler(props: &Value, key: &str) -> Option<String> {
    props.get(key)?.get("$fn")?.as_str().map(str::to_string)
}

fn kids(node: &Value) -> &[Value] {
    node.get("children").and_then(|c| c.as_array()).map(Vec::as_slice).unwrap_or(&[])
}

fn ty(node: &Value) -> &str {
    node.get("type").and_then(|t| t.as_str()).unwrap_or("")
}

fn props(node: &Value) -> &Value {
    node.get("props").unwrap_or(&Value::Null)
}

/// `title` may be a string or `{ value, tooltip }`.
fn title_of(props: &Value, key: &str) -> String {
    match props.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o.get("value").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

pub struct Ctx<'a> {
    pub assets: &'a Path,
    pub dark: bool,
}

impl Ctx<'_> {
    fn icon(&self, value: Option<&Value>) -> IconSpec {
        value.map(|v| super::images::image_like(v, self.assets, self.dark)).unwrap_or(IconSpec::None)
    }
}

// ---- Actions ------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ExtAction {
    pub title: String,
    pub icon: IconSpec,
    pub chord: Option<Chord>,
    pub destructive: bool,
    pub handler: Option<String>,
    pub section: Option<String>,
}

fn key_from(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "delete" | "deleteforward" => Key::Delete,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "space" => Key::Space,
        "arrowup" | "up" => Key::ArrowUp,
        "arrowdown" | "down" => Key::ArrowDown,
        "arrowleft" | "left" => Key::ArrowLeft,
        "arrowright" | "right" => Key::ArrowRight,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "home" => Key::Home,
        "end" => Key::End,
        "escape" => Key::Escape,
        "," => Key::Comma,
        "." => Key::Period,
        "/" => Key::Slash,
        "-" => Key::Minus,
        "=" => Key::Equals,
        "[" => Key::OpenBracket,
        "]" => Key::CloseBracket,
        ";" => Key::Semicolon,
        "'" => Key::Quote,
        "\\" => Key::Backslash,
        "`" => Key::Backtick,
        _ => return Key::from_name(&lower.to_ascii_uppercase()).or_else(|| Key::from_name(name)),
    })
}

/// `{modifiers, key}`, or the per-platform `{ macOS: {...}, Windows: {...} }` form. On Windows
/// Raycast reads ⌘ as Ctrl.
pub fn shortcut(value: Option<&Value>) -> Option<Chord> {
    let value = value?;
    let spec = value.get("Windows").or_else(|| value.get("windows")).or_else(|| value.get("macOS")).unwrap_or(value);
    let key = key_from(spec.get("key")?.as_str()?)?;
    let mut chord = Chord::plain(key);
    for m in spec.get("modifiers").and_then(|m| m.as_array()).into_iter().flatten() {
        match m.as_str().unwrap_or("") {
            "cmd" | "ctrl" | "control" => chord.ctrl = true,
            "opt" | "alt" | "option" => chord.alt = true,
            "shift" => chord.shift = true,
            _ => {}
        }
    }
    Some(chord)
}

pub fn action_panel(node: Option<&Value>, ctx: &Ctx) -> Vec<ExtAction> {
    let mut out = Vec::new();
    if let Some(node) = node {
        collect_actions(node, None, ctx, &mut out);
    }
    out
}

fn collect_actions(node: &Value, section: Option<String>, ctx: &Ctx, out: &mut Vec<ExtAction>) {
    match ty(node) {
        "Action" => {
            let p = props(node);
            out.push(ExtAction {
                title: title_of(p, "title"),
                icon: ctx.icon(p.get("icon")),
                chord: shortcut(p.get("shortcut")),
                destructive: s(p, "style").as_deref() == Some("destructive"),
                handler: handler(p, "onAction"),
                section,
            });
        }
        "ActionPanel.Section" => {
            let title = s(props(node), "title");
            for child in kids(node) {
                collect_actions(child, title.clone().or(section.clone()), ctx, out);
            }
        }
        "ActionPanel.Submenu" => {
            let title = title_of(props(node), "title");
            let before = out.len();
            for child in kids(node) {
                collect_actions(child, Some(title.clone()), ctx, out);
            }
            for action in &mut out[before..] {
                action.title = format!("{title} › {}", action.title);
            }
        }
        _ => {
            for child in kids(node) {
                collect_actions(child, section.clone(), ctx, out);
            }
        }
    }
}

// ---- Shared pieces ------------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct Dropdown {
    pub tooltip: String,
    pub items: Vec<(String, String)>,
    pub value: Option<String>,
    pub default_value: Option<String>,
    pub on_change: Option<String>,
    pub node_id: u64,
}

fn dropdown(node: Option<&Value>) -> Option<Dropdown> {
    let node = node?;
    let p = props(node);
    let mut items = Vec::new();
    fn walk(n: &Value, out: &mut Vec<(String, String)>) {
        for c in kids(n) {
            if ty(c).ends_with(".Item") {
                let p = props(c);
                out.push((title_of(p, "title"), s(p, "value").unwrap_or_default()));
            } else {
                walk(c, out);
            }
        }
    }
    walk(node, &mut items);
    Some(Dropdown {
        tooltip: s(p, "tooltip").or_else(|| s(p, "placeholder")).unwrap_or_default(),
        items,
        value: s(p, "value"),
        default_value: s(p, "defaultValue"),
        on_change: handler(p, "onChange"),
        node_id: node.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
    })
}

#[derive(Clone, Debug, Default)]
pub struct Common {
    pub navigation_title: Option<String>,
    pub is_loading: bool,
    pub placeholder: Option<String>,
    pub filtering: bool,
    pub on_search_text_change: Option<String>,
    pub search_text: Option<String>,
    pub on_selection_change: Option<String>,
    pub selected_item_id: Option<String>,
    pub dropdown: Option<Dropdown>,
    pub actions: Vec<ExtAction>,
}

fn common(node: &Value, ctx: &Ctx) -> Common {
    let p = props(node);
    let filtering = match p.get("filtering") {
        Some(Value::Bool(v)) => *v,
        Some(Value::Object(_)) => true,
        _ => handler(p, "onSearchTextChange").is_none(),
    };
    Common {
        navigation_title: s(p, "navigationTitle"),
        is_loading: b(p, "isLoading").unwrap_or(false),
        placeholder: s(p, "searchBarPlaceholder"),
        filtering,
        on_search_text_change: handler(p, "onSearchTextChange"),
        search_text: s(p, "searchText"),
        on_selection_change: handler(p, "onSelectionChange"),
        selected_item_id: s(p, "selectedItemId"),
        dropdown: dropdown(p.get("searchBarAccessory")),
        actions: action_panel(p.get("actions"), ctx),
    }
}

#[derive(Clone, Debug)]
pub struct EmptyView {
    pub title: String,
    pub description: String,
    pub icon: IconSpec,
    pub actions: Vec<ExtAction>,
}

fn empty_view(node: &Value, ctx: &Ctx) -> EmptyView {
    let p = props(node);
    EmptyView {
        title: title_of(p, "title"),
        description: s(p, "description").unwrap_or_default(),
        icon: ctx.icon(p.get("icon")),
        actions: action_panel(p.get("actions"), ctx),
    }
}

// ---- Detail -------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum Meta {
    Label { title: String, text: String, icon: IconSpec, color: Option<[u8; 3]> },
    Link { title: String, text: String, target: String },
    Tags { title: String, tags: Vec<(String, Option<[u8; 3]>, IconSpec)> },
    Separator,
}

fn metadata(node: Option<&Value>, ctx: &Ctx) -> Vec<Meta> {
    let mut out = Vec::new();
    let Some(node) = node else { return out };
    for c in kids(node) {
        let p = props(c);
        match ty(c) {
            "Detail.Metadata.Label" => {
                let (text, color) = match p.get("text") {
                    Some(Value::Object(o)) => (
                        o.get("value").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                        o.get("color").and_then(|c| super::images::color(c, ctx.dark)),
                    ),
                    Some(Value::String(t)) => (t.clone(), None),
                    Some(Value::Number(n)) => (n.to_string(), None),
                    _ => (String::new(), None),
                };
                out.push(Meta::Label { title: title_of(p, "title"), text, icon: ctx.icon(p.get("icon")), color });
            }
            "Detail.Metadata.Link" => out.push(Meta::Link {
                title: title_of(p, "title"),
                text: s(p, "text").unwrap_or_default(),
                target: s(p, "target").unwrap_or_default(),
            }),
            "Detail.Metadata.TagList" => {
                let tags = kids(c)
                    .iter()
                    .map(|t| {
                        let tp = props(t);
                        (s(tp, "text").unwrap_or_default(), tp.get("color").and_then(|c| super::images::color(c, ctx.dark)), ctx.icon(tp.get("icon")))
                    })
                    .collect();
                out.push(Meta::Tags { title: title_of(p, "title"), tags });
            }
            "Detail.Metadata.Separator" => out.push(Meta::Separator),
            _ => {}
        }
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct DetailView {
    pub markdown: String,
    pub metadata: Vec<Meta>,
    pub actions: Vec<ExtAction>,
    pub navigation_title: Option<String>,
    pub is_loading: bool,
}

fn detail(node: &Value, ctx: &Ctx) -> DetailView {
    let p = props(node);
    DetailView {
        markdown: s(p, "markdown").unwrap_or_default(),
        metadata: metadata(p.get("metadata"), ctx),
        actions: action_panel(p.get("actions"), ctx),
        navigation_title: s(p, "navigationTitle"),
        is_loading: b(p, "isLoading").unwrap_or(false),
    }
}

// ---- List ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Accessory {
    pub text: String,
    pub icon: IconSpec,
    pub color: Option<[u8; 3]>,
    pub tag: bool,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub icon: IconSpec,
    pub accessories: Vec<Accessory>,
    pub keywords: Vec<String>,
    pub actions: Vec<ExtAction>,
    pub detail: Option<DetailView>,
    /// Grid only: the cell's image or colour.
    pub content: IconSpec,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug)]
pub struct ListView {
    pub common: Common,
    pub sections: Vec<Section>,
    pub show_detail: bool,
    pub empty: Option<EmptyView>,
    /// Grid only.
    pub columns: usize,
    pub aspect: f32,
    pub is_grid: bool,
}

fn accessories(value: Option<&Value>, ctx: &Ctx) -> Vec<Accessory> {
    let mut out = Vec::new();
    for a in value.and_then(|v| v.as_array()).into_iter().flatten() {
        let icon = ctx.icon(a.get("icon"));
        if let Some(tag) = a.get("tag") {
            let (text, color) = match tag {
                Value::Object(o) => (
                    match o.get("value") {
                        Some(Value::String(s)) => s.clone(),
                        Some(Value::Number(n)) => n.to_string(),
                        Some(Value::Object(d)) if d.contains_key("$date") => d["$date"].as_str().unwrap_or("").chars().take(10).collect(),
                        _ => String::new(),
                    },
                    o.get("color").and_then(|c| super::images::color(c, ctx.dark)),
                ),
                Value::String(s) => (s.clone(), None),
                _ => (String::new(), None),
            };
            out.push(Accessory { text, icon, color, tag: true });
            continue;
        }
        let (text, color) = match a.get("text") {
            Some(Value::Object(o)) => (
                o.get("value").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                o.get("color").and_then(|c| super::images::color(c, ctx.dark)),
            ),
            Some(Value::String(s)) => (s.clone(), None),
            Some(Value::Number(n)) => (n.to_string(), None),
            _ => match a.get("date") {
                Some(Value::Object(d)) => (relative_date(d.get("$date").and_then(|v| v.as_str()).unwrap_or("")), None),
                _ => (String::new(), None),
            },
        };
        if !text.is_empty() || !matches!(icon, IconSpec::None) {
            out.push(Accessory { text, icon, color, tag: false });
        }
    }
    out
}

fn relative_date(iso: &str) -> String {
    // "2026-11-29T21:05:00.000Z" → keep it short; the palette has no date library.
    iso.chars().take(10).collect()
}

fn item(node: &Value, ctx: &Ctx, grid: bool) -> Item {
    let p = props(node);
    let id = s(p, "id");
    let node_id = node.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
    let content = if grid {
        match p.get("content") {
            Some(Value::Object(o)) if o.contains_key("color") => {
                super::images::color(&o["color"], ctx.dark).map(IconSpec::Swatch).unwrap_or(IconSpec::None)
            }
            Some(Value::Object(o)) if o.contains_key("value") && !o.contains_key("source") => ctx.icon(o.get("value")),
            other => ctx.icon(other),
        }
    } else {
        IconSpec::None
    };
    Item {
        key: id.clone().unwrap_or_else(|| format!("node-{node_id}")),
        id,
        title: title_of(p, "title"),
        subtitle: title_of(p, "subtitle"),
        icon: ctx.icon(p.get("icon")),
        accessories: if grid {
            p.get("accessory").map(|a| accessories(Some(&Value::Array(vec![a.clone()])), ctx)).unwrap_or_default()
        } else {
            accessories(p.get("accessories"), ctx)
        },
        keywords: p.get("keywords").and_then(|k| k.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default(),
        actions: action_panel(p.get("actions"), ctx),
        detail: p.get("detail").map(|d| detail(d, ctx)),
        content,
    }
}

fn list(node: &Value, ctx: &Ctx, grid: bool) -> ListView {
    let p = props(node);
    let mut sections: Vec<Section> = Vec::new();
    let mut loose = Vec::new();
    let mut empty = None;
    let item_type = if grid { "Grid.Item" } else { "List.Item" };
    let section_type = if grid { "Grid.Section" } else { "List.Section" };
    fn walk(n: &Value, ctx: &Ctx, grid: bool, item_type: &str, section_type: &str, sections: &mut Vec<Section>, loose: &mut Vec<Item>, empty: &mut Option<EmptyView>) {
        for c in kids(n) {
            let t = ty(c);
            if t == item_type {
                loose.push(item(c, ctx, grid));
            } else if t == section_type {
                if !loose.is_empty() {
                    sections.push(Section { title: String::new(), items: std::mem::take(loose) });
                }
                let mut items = Vec::new();
                let mut nested_sections = Vec::new();
                let mut nested_empty = None;
                walk(c, ctx, grid, item_type, section_type, &mut nested_sections, &mut items, &mut nested_empty);
                sections.push(Section { title: title_of(props(c), "title"), items });
            } else if t.ends_with("EmptyView") {
                *empty = Some(empty_view(c, ctx));
            } else if !t.ends_with("Dropdown") {
                walk(c, ctx, grid, item_type, section_type, sections, loose, empty);
            }
        }
    }
    walk(node, ctx, grid, item_type, section_type, &mut sections, &mut loose, &mut empty);
    if !loose.is_empty() {
        sections.push(Section { title: String::new(), items: loose });
    }
    let columns = p
        .get("columns")
        .and_then(|c| c.as_u64())
        .map(|c| c.clamp(1, 8) as usize)
        .unwrap_or(match s(p, "itemSize").as_deref() {
            Some("small") => 8,
            Some("large") => 3,
            _ => 5,
        });
    let aspect = match s(p, "aspectRatio").as_deref() {
        Some("3/2") => 1.5,
        Some("2/3") => 2.0 / 3.0,
        Some("4/3") => 4.0 / 3.0,
        Some("3/4") => 0.75,
        Some("16/9") => 16.0 / 9.0,
        Some("9/16") => 9.0 / 16.0,
        _ => 1.0,
    };
    ListView {
        common: common(node, ctx),
        sections,
        show_detail: b(p, "isShowingDetail").unwrap_or(false),
        empty,
        columns,
        aspect,
        is_grid: grid,
    }
}

// ---- Form ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Field {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub placeholder: String,
    pub info: String,
    pub error: Option<String>,
    pub value: Value,
    pub label: String,
    pub text: String,
    pub items: Vec<(String, String)>,
    pub on_change: Option<String>,
    pub can_choose_directories: bool,
    pub allow_multiple: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FormView {
    pub navigation_title: Option<String>,
    pub is_loading: bool,
    pub fields: Vec<Field>,
    pub actions: Vec<ExtAction>,
}

fn form(node: &Value, ctx: &Ctx) -> FormView {
    let p = props(node);
    let mut fields = Vec::new();
    for c in kids(node) {
        let cp = props(c);
        let kind = ty(c).trim_start_matches("Form.").to_string();
        if kind.is_empty() {
            continue;
        }
        let mut items = Vec::new();
        fn walk(n: &Value, out: &mut Vec<(String, String)>) {
            for c in kids(n) {
                if ty(c).ends_with(".Item") {
                    let p = props(c);
                    out.push((title_of(p, "title"), s(p, "value").unwrap_or_default()));
                } else {
                    walk(c, out);
                }
            }
        }
        walk(c, &mut items);
        fields.push(Field {
            id: s(cp, "id").unwrap_or_else(|| format!("field-{}", fields.len())),
            kind,
            title: title_of(cp, "title"),
            placeholder: s(cp, "placeholder").unwrap_or_default(),
            info: s(cp, "info").unwrap_or_default(),
            error: s(cp, "error"),
            value: cp.get("value").cloned().unwrap_or(Value::Null),
            label: s(cp, "label").unwrap_or_default(),
            text: s(cp, "text").unwrap_or_default(),
            items,
            on_change: handler(cp, "onTinycastChange"),
            can_choose_directories: b(cp, "canChooseDirectories").unwrap_or(false),
            allow_multiple: b(cp, "allowMultipleSelection").unwrap_or(false),
        });
    }
    FormView {
        navigation_title: s(p, "navigationTitle"),
        is_loading: b(p, "isLoading").unwrap_or(false),
        fields,
        actions: action_panel(p.get("actions"), ctx),
    }
}

// ---- Menu bar -----------------------------------------------------------------------------------

fn menu_bar(node: &Value, ctx: &Ctx) -> ListView {
    let mut sections = vec![Section { title: String::new(), items: Vec::new() }];
    fn walk(n: &Value, ctx: &Ctx, sections: &mut Vec<Section>) {
        for c in kids(n) {
            let p = props(c);
            match ty(c) {
                "MenuBarExtra.Item" => {
                    let node_id = c.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
                    let actions = handler(p, "onAction")
                        .map(|h| vec![ExtAction { title: crate::i18n::tr("Run").to_string(), icon: IconSpec::None, chord: None, destructive: false, handler: Some(h), section: None }])
                        .unwrap_or_default();
                    if let Some(last) = sections.last_mut() {
                        last.items.push(Item {
                            key: format!("node-{node_id}"),
                            id: None,
                            title: title_of(p, "title"),
                            subtitle: title_of(p, "subtitle"),
                            icon: ctx.icon(p.get("icon")),
                            accessories: Vec::new(),
                            keywords: Vec::new(),
                            actions,
                            detail: None,
                            content: IconSpec::None,
                        });
                    }
                }
                "MenuBarExtra.Section" | "MenuBarExtra.Submenu" => {
                    sections.push(Section { title: title_of(p, "title"), items: Vec::new() });
                    walk(c, ctx, sections);
                }
                _ => walk(c, ctx, sections),
            }
        }
    }
    walk(node, ctx, &mut sections);
    sections.retain(|s| !s.items.is_empty());
    let p = props(node);
    ListView {
        common: Common {
            navigation_title: s(p, "title").or_else(|| s(p, "tooltip")),
            is_loading: b(p, "isLoading").unwrap_or(false),
            filtering: true,
            ..Default::default()
        },
        sections,
        show_detail: false,
        empty: None,
        columns: 1,
        aspect: 1.0,
        is_grid: false,
    }
}

// ---- Root ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum View {
    List(ListView),
    Detail(DetailView),
    Form(FormView),
    Loading,
}

/// The active screen of the navigation stack, read into a `View`.
pub fn read(tree: &Value, ctx: &Ctx) -> View {
    let root = kids(tree);
    let screen = root.iter().rev().find(|n| ty(n) == "__screen" && b(props(n), "active").unwrap_or(false)).or_else(|| root.last());
    let Some(screen) = screen else { return View::Loading };
    let top = if ty(screen) == "__screen" { kids(screen).iter().find(|n| ty(n) != "#text") } else { Some(screen) };
    let Some(top) = top else { return View::Loading };
    find_view(top, ctx).unwrap_or(View::Loading)
}

fn find_view(node: &Value, ctx: &Ctx) -> Option<View> {
    match ty(node) {
        "List" => Some(View::List(list(node, ctx, false))),
        "Grid" => Some(View::List(list(node, ctx, true))),
        "Detail" => Some(View::Detail(detail(node, ctx))),
        "Form" => Some(View::Form(form(node, ctx))),
        "MenuBarExtra" => Some(View::List(menu_bar(node, ctx))),
        _ => kids(node).iter().find_map(|c| find_view(c, ctx)),
    }
}
