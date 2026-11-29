//! A small CommonMark renderer for extension `Detail` views: headings, paragraphs, emphasis, inline
//! and fenced code, lists, quotes, rules, simple tables and images (remote, local, animated GIFs,
//! honouring Raycast's `?raycast-width=…&raycast-height=…` hints).

use super::icons::{self, IconCache};
use crate::features::catalog::IconSpec;
use crate::theme::Palette;
use eframe::egui::{self, Color32, FontFamily, FontId, Stroke, text::LayoutJob, text::TextFormat};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::path::Path;

struct Style {
    bold: u32,
    italic: u32,
    strike: u32,
    code: bool,
    link: u32,
    heading: Option<HeadingLevel>,
}

fn image_spec(url: &str, assets: &Path) -> IconSpec {
    let clean = url.split(['?', '#']).next().unwrap_or(url);
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("data:") {
        return IconSpec::Url(url.to_string());
    }
    let local = clean.strip_prefix("file://").unwrap_or(clean);
    let decoded = local.replace("%20", " ");
    let path = Path::new(&decoded);
    if path.is_absolute() {
        IconSpec::Image(path.to_path_buf())
    } else {
        IconSpec::Image(assets.join(path))
    }
}

fn size_hint(url: &str) -> (Option<f32>, Option<f32>) {
    let Some((_, query)) = url.split_once('?') else { return (None, None) };
    let mut w = None;
    let mut h = None;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            match k {
                "raycast-width" => w = v.parse().ok(),
                "raycast-height" => h = v.parse().ok(),
                _ => {}
            }
        }
    }
    (w, h)
}

pub fn render(ui: &mut egui::Ui, markdown: &str, assets: &Path, palette: &Palette, cache: &mut IconCache) {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    let parser = Parser::new_ext(markdown, options);

    let mut job = LayoutJob::default();
    let mut style = Style { bold: 0, italic: 0, strike: 0, code: false, link: 0, heading: None };
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut in_image: Option<String> = None;
    let mut code_block: Option<String> = None;
    let mut quote = 0u32;
    let mut table_row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_table_head = false;
    let width = ui.available_width();

    let flush = |ui: &mut egui::Ui, job: &mut LayoutJob, quote: u32| {
        if job.text.trim().is_empty() {
            *job = LayoutJob::default();
            return;
        }
        let mut done = std::mem::take(job);
        done.wrap.max_width = ui.available_width() - quote as f32 * 12.0;
        if quote > 0 {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::vec2(3.0, 18.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 1.5, palette.border);
                ui.add(egui::Label::new(done).wrap());
            });
        } else {
            ui.add(egui::Label::new(done).wrap());
        }
        ui.add_space(6.0);
    };

    let push_text = |job: &mut LayoutJob, text: &str, style: &Style| {
        let size = match style.heading {
            Some(HeadingLevel::H1) => 22.0,
            Some(HeadingLevel::H2) => 19.0,
            Some(HeadingLevel::H3) => 16.5,
            Some(_) => 15.0,
            None => 14.0,
        };
        let family = if style.code {
            FontFamily::Monospace
        } else if style.bold > 0 || style.heading.is_some() {
            FontFamily::Name(super::fonts::SEMIBOLD.into())
        } else {
            FontFamily::Proportional
        };
        let color = if style.link > 0 { Color32::from_rgb(0x4c, 0x9a, 0xff) } else { palette.text_primary };
        let mut format = TextFormat::simple(FontId::new(if style.code { size - 1.0 } else { size }, family), color);
        format.italics = style.italic > 0;
        if style.strike > 0 {
            format.strikethrough = Stroke::new(1.0, palette.text_secondary);
        }
        if style.link > 0 {
            format.underline = Stroke::new(1.0, color.gamma_multiply(0.6));
        }
        if style.code {
            format.background = palette.control_surface;
        }
        job.append(text, 0.0, format);
    };

    for event in parser {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                flush(ui, &mut job, quote);
                in_image = Some(dest_url.to_string());
            }
            Event::End(TagEnd::Image) => {
                if let Some(url) = in_image.take() {
                    draw_image(ui, &url, assets, palette, cache, width);
                }
            }
            _ if in_image.is_some() => {}
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(ui, &mut job, quote);
                let _ = matches!(kind, CodeBlockKind::Fenced(_));
                code_block = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(code) = code_block.take() {
                    egui::Frame::new().fill(palette.control_surface).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::Label::new(egui::RichText::new(code.trim_end()).font(FontId::monospace(12.5)).color(palette.text_primary)).wrap());
                    });
                    ui.add_space(6.0);
                }
            }
            Event::Text(text) if code_block.is_some() => {
                if let Some(c) = code_block.as_mut() {
                    c.push_str(&text);
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(ui, &mut job, quote);
                style.heading = Some(level);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(ui, &mut job, quote);
                style.heading = None;
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => flush(ui, &mut job, quote),
            Event::Start(Tag::BlockQuote(_)) => {
                flush(ui, &mut job, quote);
                quote += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(ui, &mut job, quote);
                quote = quote.saturating_sub(1);
            }
            Event::Start(Tag::List(start)) => {
                flush(ui, &mut job, quote);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(ui, &mut job, quote);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(ui, &mut job, quote);
                let depth = lists.len().saturating_sub(1);
                let bullet = match lists.last_mut() {
                    Some(Some(n)) => {
                        let b = format!("{n}. ");
                        *n += 1;
                        b
                    }
                    _ => "•  ".to_string(),
                };
                push_text(&mut job, &format!("{}{bullet}", "    ".repeat(depth)), &style);
            }
            Event::End(TagEnd::Item) => flush(ui, &mut job, quote),
            Event::TaskListMarker(done) => push_text(&mut job, if done { "☑ " } else { "☐ " }, &style),
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { .. }) => style.link += 1,
            Event::End(TagEnd::Link) => style.link = style.link.saturating_sub(1),
            Event::Start(Tag::Table(_)) => flush(ui, &mut job, quote),
            Event::Start(Tag::TableHead) => in_table_head = true,
            Event::End(TagEnd::TableHead) => {
                let line = table_row.join("   │   ");
                ui.label(egui::RichText::new(line).font(super::fonts::semibold(13.0)).color(palette.text_primary));
                table_row.clear();
                in_table_head = false;
            }
            Event::Start(Tag::TableRow) => table_row.clear(),
            Event::End(TagEnd::TableRow) => {
                let line = table_row.join("   │   ");
                ui.label(egui::RichText::new(line).font(FontId::proportional(13.0)).color(palette.text_secondary));
                table_row.clear();
            }
            Event::Start(Tag::TableCell) => cell.clear(),
            Event::End(TagEnd::TableCell) => table_row.push(std::mem::take(&mut cell)),
            Event::End(TagEnd::Table) => {
                let _ = in_table_head;
                ui.add_space(6.0);
            }
            Event::Text(text) => {
                if !table_row.is_empty() || in_table_head || !cell.is_empty() {
                    cell.push_str(&text);
                } else {
                    push_text(&mut job, &text, &style);
                }
            }
            Event::Code(text) => {
                style.code = true;
                push_text(&mut job, &text, &style);
                style.code = false;
            }
            Event::SoftBreak => push_text(&mut job, " ", &style),
            Event::HardBreak => push_text(&mut job, "\n", &style),
            Event::Rule => {
                flush(ui, &mut job, quote);
                ui.separator();
            }
            _ => {}
        }
    }
    flush(ui, &mut job, quote);
}

fn draw_image(ui: &mut egui::Ui, url: &str, assets: &Path, palette: &Palette, cache: &mut IconCache, width: f32) {
    let spec = image_spec(url, assets);
    let (hint_w, hint_h) = size_hint(url);
    let max_w = hint_w.unwrap_or(width).min(width);
    let px = icons::px_for(max_w, ui.ctx().pixels_per_point());
    let key = icons::IconKey { spec, px };
    let ctx = ui.ctx().clone();
    let missing = cache.is_missing(&key);
    let size = match cache.texture_at(&key, Some(&ctx)) {
        Some(texture) => {
            let s = texture.size_vec2();
            let mut w = max_w.min(s.x / ctx.pixels_per_point() * 1.5).max(16.0);
            if let Some(h) = hint_h {
                w = w.min(h * s.x / s.y);
            }
            egui::vec2(w, w * s.y / s.x)
        }
        None if missing => egui::vec2(max_w, 0.0),
        None => egui::vec2(max_w, hint_h.unwrap_or(max_w * 0.56).min(220.0)),
    };
    if size.y <= 0.0 {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if let Some(texture) = cache.texture_at(&key, Some(&ctx)) {
        ui.painter().image(texture.id(), rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
    } else {
        ui.painter().rect_filled(rect, 8.0, palette.icon_placeholder);
    }
    ui.add_space(6.0);
}
