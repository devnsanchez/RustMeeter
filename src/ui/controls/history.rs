//! Short input-level history in the visible strip. No audio samples, timers
//! or persistent state. One bucket holds the peak of 50 ms of UI readings.
use super::*;

const COUNT: usize = 48;

#[derive(Clone, Copy)]
struct History {
    source: Id,
    pass: u64,
    bucket: u64,
    values: [f32; COUNT],
}

impl History {
    fn new(source: Id) -> Self {
        Self {
            source,
            pass: 0,
            bucket: 0,
            values: [0.; COUNT],
        }
    }

    fn sample(&mut self, source: Id, pass: u64, bucket: u64, level: f32) {
        let elapsed = bucket.saturating_sub(self.bucket);
        if self.source != source || pass > self.pass + 1 || elapsed >= COUNT as u64 {
            self.values.fill(0.);
        } else if elapsed > 0 {
            let steps = elapsed as usize;
            self.values.rotate_left(steps);
            self.values[COUNT - steps..].fill(0.);
        }
        self.source = source;
        self.pass = pass;
        self.bucket = bucket;
        self.values[COUNT - 1] = self.values[COUNT - 1].max(level).min(1.);
    }
}

pub(super) fn height(strip: Rect) -> f32 {
    if strip.height() < 385. {
        0.
    } else {
        (strip.height() * 0.078).clamp(34., 54.)
    }
}

pub(super) fn show(ui: &Ui, r: Rect, index: usize, source: Option<&str>, peak: f32, ink: Color32) {
    let c = colors(ui);
    fill(ui, r, 5, c.dark);
    let area = r.shrink2(vec2(5., 3.));
    for i in 1..6 {
        ui.painter().vline(
            area.left() + area.width() * i as f32 / 6.,
            area.y_range(),
            Stroke::new(1_f32, studio::tint(c.dark, c.line, 0.45)),
        );
    }
    ui.painter().hline(
        r.x_range().shrink(4.),
        r.center().y,
        Stroke::new(1_f32, c.line),
    );
    let Some(source) = source else { return };
    let source = Id::new(source);
    let key = Id::new(("peak-history", index));
    let pass = ui.ctx().cumulative_pass_nr();
    let bucket = ui.input(|input| (input.time * 20.) as u64);
    let samples = ui.data_mut(|data| {
        let history = data.get_temp_mut_or_insert_with(key, || History::new(source));
        history.sample(source, pass, bucket, peak);
        history.values
    });
    if samples.iter().all(|&value| value <= 0.001) {
        return;
    }
    let step = area.width() / COUNT as f32;
    let mut trace = Mesh::default();
    trace.reserve_vertices(COUNT * 4);
    trace.reserve_triangles(COUNT * 2);
    for (i, value) in samples.into_iter().enumerate() {
        if value <= 0.001 {
            continue;
        }
        let height = (value.sqrt() * area.height()).max(2.);
        let x = area.left() + (i as f32 + 0.5) * step;
        let center = pos2(x, area.center().y);
        let bar = Rect::from_center_size(center, vec2((step - 0.8).clamp(1., 3.), height));
        trace.add_colored_rect(
            bar,
            studio::tint(c.dark, ink, 0.4 + 0.6 * (i + 1) as f32 / COUNT as f32),
        );
    }
    if !trace.is_empty() {
        ui.painter().add(trace);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_coalesce_and_age_by_time_instead_of_frame_rate() {
        let source = Id::new(0);
        let mut h = History::new(source);
        h.sample(source, 1, 21, 0.75);
        h.sample(source, 2, 21, 0.2);
        h.sample(source, 3, 24, 1.5);
        assert_eq!(&h.values[COUNT - 4..], &[0.75, 0., 0., 1.]);
        h.sample(source, 4, 24 + COUNT as u64, 0.);
        assert_eq!(h.values, [0.; COUNT]);
    }

    #[test]
    fn changing_source_or_leaving_the_console_removes_old_peaks() {
        let a = Id::new(1);
        let b = Id::new(2);
        let mut h = History::new(a);
        h.sample(a, 1, 36, 1.);
        h.sample(b, 2, 36, 0.);
        assert_eq!(h.values, [0.; COUNT]);
        h.sample(b, 3, 42, 1.);
        h.sample(b, 5, 43, 0.);
        assert_eq!(h.values, [0.; COUNT]);
    }
}
