use super::*;

// The console reads the same snapshot and textures as the routing matrix.
// Match the loopback by device name, regardless of grid order and strip label.
pub(in crate::ui) struct IconRow<'a> {
    name: &'static str,
    apps: Vec<&'a App>,
    icons: &'a HashMap<String, Option<TextureHandle>>,
}

impl Applications {
    pub(in crate::ui) fn icons_on(&self, input: Option<&str>) -> Option<IconRow<'_>> {
        let name = endpoints::identify(input?.strip_prefix(endpoints::LOOPBACK)?)?;
        if !endpoints::SOURCES.contains(&name) {
            return None;
        }
        let apps: Vec<_> = self
            .snapshot
            .as_ref()?
            .apps
            .iter()
            .filter(|a| a.outputs.contains(&name))
            .collect();
        (!apps.is_empty()).then_some(IconRow {
            name,
            apps,
            icons: &self.icons,
        })
    }
}

fn slots(width: f32, step: f32, count: usize) -> (usize, usize) {
    let capacity = (width / step).floor().max(2.) as usize;
    let visible = if count > capacity {
        capacity - 1
    } else {
        count
    };
    (visible, count - visible)
}

impl IconRow<'_> {
    pub(in crate::ui) fn show(
        &self,
        ui: &mut Ui,
        row: Rect,
        strip: usize,
    ) -> Option<ChannelAction> {
        let palette = settings::colors(ui);
        let size = (row.height() - 3.).min(23.);
        let step = size + 6.;
        let (visible, extra) = slots(row.width(), step, self.apps.len());
        let cy = row.center().y;
        let count = visible + usize::from(extra > 0);
        let x = row.center().x - count as f32 * step * 0.5;
        let mut action = None;
        for (i, app) in self.apps.iter().take(visible).enumerate() {
            let single = self.apps.len() == 1;
            let cell = if single {
                row
            } else {
                box_at(x + i as f32 * step, row.top(), step, row.height())
            };
            let response = ui
                .interact(
                    cell,
                    ui.id().with(("strip-app", strip, &app.path)),
                    Sense::click(),
                )
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!(
                    "{} · {}\nModifier l’affectation",
                    app.name, self.name
                ));
            if response.hovered() {
                fill(ui, cell, 6, palette.line);
            }
            if response.clicked() {
                action = Some(ChannelAction::Applications(self.name, app.name.clone()));
            }
            let mut left = cell.center().x - size / 2.;
            if single {
                let font = FontId::proportional(if size < 20. { 11. } else { 13. });
                let width = ui
                    .painter()
                    .layout_no_wrap(app.name.clone(), font.clone(), TEXT)
                    .size()
                    .x
                    .min(row.width() - size - 16.);
                left -= (width + 6.) / 2.;
                label(
                    ui,
                    box_at(left + size + 6., cy - 9., width + 1., 18.),
                    &app.name,
                    font.size,
                    if app.active { TEXT } else { palette.soft },
                );
            }
            let badge = box_at(left, cy - size / 2., size, size);
            if let Some(Some(texture)) = self.icons.get(&app.path) {
                ui.painter().image(
                    texture.id(),
                    badge,
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
            } else {
                fill(ui, badge, 5, palette.secondary.gamma_multiply(0.18));
                let letter = app.name.chars().take(1).collect::<String>().to_uppercase();
                center(ui, badge, &letter, size * 0.62, palette.secondary);
            }
        }
        if extra != 0 {
            let more = box_at(x + visible as f32 * step, row.top(), step, row.height());
            let response = ui
                .interact(more, ui.id().with(("more-apps", strip)), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_ui(|ui| {
                    for app in &self.apps[visible..] {
                        ui.label(&app.name);
                    }
                });
            fill(
                ui,
                more.shrink(1.),
                5,
                if response.hovered() {
                    palette.line
                } else {
                    palette.bg
                },
            );
            center(ui, more, &format!("+{extra}"), 11., palette.secondary);
            if response.clicked() {
                action = Some(ChannelAction::Applications(self.name, String::new()));
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overflow_reserves_a_slot_only_when_needed() {
        assert_eq!(slots(108., 29., 1), (1, 0));
        assert_eq!(slots(108., 29., 3), (3, 0));
        assert_eq!(slots(108., 29., 4), (2, 2));
        assert_eq!(slots(150., 29., 12), (4, 8));
    }
}
