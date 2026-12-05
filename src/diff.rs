use crate::git;
use eframe::egui::{self, Color32, RichText, Ui};

pub struct Diff {
    pub text: String,
    pub patches: Vec<Vec<u8>>,
    pub truncated: bool,
}

impl Diff {
    pub fn from_bytes(raw: Vec<u8>, can_stage: bool) -> Self {
        const MAX_LINES: usize = 2000;
        const MAX_LINE_BYTES: usize = 1600;
        let mut truncated = raw.len() > git::DIFF_PREVIEW_BYTES;
        let decoded = String::from_utf8_lossy(&raw[..raw.len().min(git::DIFF_PREVIEW_BYTES)]);
        let mut lines = decoded.lines();
        let text = lines
            .by_ref()
            .take(MAX_LINES)
            .map(|line| {
                if line.len() > MAX_LINE_BYTES {
                    truncated = true;
                    format!("{}...", &line[..line.floor_char_boundary(MAX_LINE_BYTES)])
                } else {
                    line.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        truncated |= lines.next().is_some();
        let patches = if can_stage && !truncated {
            git::hunk_patches(&raw)
        } else {
            Vec::new()
        };
        Self {
            text,
            patches,
            truncated,
        }
    }

    pub fn show(&self, ui: &mut Ui, split: bool, staged: bool) -> Option<Vec<u8>> {
        let light = !ui.visuals().dark_mode;
        let mut clicked = None;
        let mut old = 0;
        let mut new = 0;
        let mut hunk = 0;
        let mut line_index = 0;
        let mut in_hunk = false;
        let mut lines = self.text.lines().peekable();
        while let Some(line) = lines.next() {
            if line.starts_with("@@ ") {
                in_hunk = true;
                line_index = 0;
                let mut header = line.split_whitespace().skip(1);
                old = line_number(header.next());
                new = line_number(header.next());
                egui::Frame::new()
                    .fill(if light {
                        Color32::from_rgb(232, 230, 250)
                    } else {
                        Color32::from_rgb(48, 41, 66)
                    })
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if hunk < self.patches.len()
                                && ui
                                    .small_button(if staged {
                                        tr!("Unstage hunk", "Убрать блок")
                                    } else {
                                        tr!("Stage hunk", "Добавить блок")
                                    })
                                    .clicked()
                            {
                                clicked = Some(self.patches[hunk].clone());
                            }
                            ui.monospace(line);
                        });
                    });
                hunk += 1;
                continue;
            }
            if line.starts_with("diff --git ") {
                in_hunk = false;
            }
            let kind = if in_hunk {
                line.as_bytes().first().copied().unwrap_or(b' ')
            } else {
                b'~'
            };
            let patch = if in_hunk {
                self.patches.get(hunk - 1)
            } else {
                None
            };
            let mut select_line = |response: egui::Response, index: usize| {
                if let Some(patch) = patch {
                    response.context_menu(|ui| {
                        if ui
                            .button(if staged {
                                tr!("Unstage line", "Убрать строку из индекса")
                            } else {
                                tr!("Stage line", "Добавить строку в индекс")
                            })
                            .clicked()
                        {
                            clicked = git::select_patch_line(patch, index, staged);
                            ui.close_menu();
                        }
                    });
                }
            };
            if split && (kind == b'-' || kind == b'+') {
                let mut removed = Vec::new();
                let mut added = Vec::new();
                let mut current = Some(line);
                while let Some(change) = current {
                    if change.starts_with('-') {
                        removed.push((old, change, line_index));
                        old += 1;
                    } else {
                        added.push((new, change, line_index));
                        new += 1;
                    }
                    line_index += 1;
                    current = if lines
                        .peek()
                        .is_some_and(|next| next.starts_with(['-', '+']))
                    {
                        lines.next()
                    } else {
                        None
                    };
                }
                for index in 0..removed.len().max(added.len()) {
                    split_row(
                        ui,
                        removed.get(index).copied(),
                        added.get(index).copied(),
                        light,
                        &mut select_line,
                    );
                }
            } else if split && kind == b' ' {
                split_row(
                    ui,
                    Some((old, line, line_index)),
                    Some((new, line, line_index)),
                    light,
                    |_, _| {},
                );
                line_index += 1;
                old += 1;
                new += 1;
            } else {
                let (left, right) = match kind {
                    b'-' => {
                        old += 1;
                        (old - 1, 0)
                    }
                    b'+' => {
                        new += 1;
                        (0, new - 1)
                    }
                    b' ' => {
                        old += 1;
                        new += 1;
                        (old - 1, new - 1)
                    }
                    _ => (0, 0),
                };
                let response = row(
                    ui,
                    &format!("{} {}", gutter(left), gutter(right)),
                    line,
                    kind,
                    light,
                );
                if matches!(kind, b'+' | b'-') {
                    select_line(response, line_index);
                }
                line_index += 1;
            }
        }
        if self.truncated {
            ui.label(tr!(
                "This diff preview was shortened. Git can show the full diff.",
                "Показано начало большого diff. Полный diff доступен через Git."
            ));
        }
        clicked
    }
}

fn line_number(field: Option<&str>) -> u32 {
    field
        .and_then(|s| s.get(1..))
        .and_then(|s| s.split(',').next())
        .and_then(|s| s.parse().ok())
        .unwrap_or_default()
}

fn gutter(number: u32) -> String {
    if number == 0 {
        "     ".into()
    } else {
        format!("{number:>5}")
    }
}

type SplitLine<'a> = (u32, &'a str, usize);

fn split_row(
    ui: &mut Ui,
    left: Option<SplitLine<'_>>,
    right: Option<SplitLine<'_>>,
    light: bool,
    mut on_change: impl FnMut(egui::Response, usize),
) {
    ui.columns(2, |cols| {
        for (ui, value) in cols.iter_mut().zip([left, right]) {
            let (number, code, index) = value.unwrap_or_default();
            let kind = code.as_bytes().first().copied().unwrap_or(b' ');
            let response = row(ui, &gutter(number), code, kind, light);
            if matches!(kind, b'+' | b'-') {
                on_change(response, index);
            }
        }
    });
}

fn row(ui: &mut Ui, gutter: &str, code: &str, kind: u8, light: bool) -> egui::Response {
    let (fill, ink) = match (light, kind) {
        (false, b'+') => (
            Color32::from_rgb(20, 54, 53),
            Color32::from_rgb(152, 238, 199),
        ),
        (false, b'-') => (
            Color32::from_rgb(65, 36, 53),
            Color32::from_rgb(255, 170, 192),
        ),
        (true, b'+') => (
            Color32::from_rgb(220, 247, 234),
            Color32::from_rgb(18, 83, 60),
        ),
        (true, b'-') => (
            Color32::from_rgb(255, 226, 235),
            Color32::from_rgb(124, 36, 66),
        ),
        (_, b'~') => (Color32::TRANSPARENT, ui.visuals().weak_text_color()),
        _ => (Color32::TRANSPARENT, ui.visuals().text_color()),
    };
    egui::Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(8, 1))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(gutter).monospace().size(12.0).weak());
                ui.label(RichText::new(code).monospace().size(13.0).color(ink));
            });
        })
        .response
        .interact(if matches!(kind, b'+' | b'-') {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        })
}
