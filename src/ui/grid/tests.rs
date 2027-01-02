use super::*;
use std::fs;

#[test]
fn wide_deck_preserves_the_saved_grid_and_compact_targets() {
    let mut grid = MixerGrid::default();
    assert!(grid.split_deck(box_at(21., 113., 948., 484.)).is_none());
    assert!(grid.split_deck(box_at(21., 113., 1238., 470.)).is_none());
    for (width, height) in [(1180., 480.), (1238., 629.), (1850., 890.), (2990., 1600.)] {
        let area = box_at(21., 113., width, height);
        let (inputs, buses) = grid.split_deck(area).unwrap();
        assert!(inputs.width() / 8. >= 108.);
        for i in 0..8 {
            let strip = deck_strip(inputs, i);
            assert!(strip.width() >= 108. && inputs.contains_rect(strip));
            if i > 0 {
                assert!(strip.left() > deck_strip(inputs, i - 1).right());
            }
        }
        assert_eq!(deck_strip(inputs, 7).right(), inputs.right());
        assert!(buses.width() >= 268. && buses.height() / 8. >= 60.);
        assert!(area.contains_rect(inputs) && area.contains_rect(buses));
        assert!(!inputs.intersects(buses));
    }
    assert_eq!(grid, MixerGrid::default());
    grid.cells.swap(8, 15);
    assert!(grid.split_deck(box_at(21., 113., 1238., 629.)).is_none());
}

#[test]
fn moving_strips_preserves_their_indices_and_reading_order_on_resize() {
    let mut grid = MixerGrid::default();
    grid.cells.swap(0, 13);
    assert!(!grid.classic());
    assert_eq!(grid.inputs().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6, 7, 0]);
    assert_eq!(grid.outputs().collect::<Vec<_>>(), [5, 0, 1, 2, 3, 4, 6, 7]);

    grid.resize(8, 3);
    grid.cells.swap(1, 23);
    let with_gap = grid.clone();
    grid.resize(8, 4);
    grid.resize(8, 3);
    assert_eq!(grid, with_gap);

    let order = grid.cells.iter().flatten().copied().collect::<Vec<_>>();
    grid.resize(8, 2);
    assert_eq!(grid.cells[15], Some(Strip::Input(1)));
    for columns in 4..=8 {
        for rows in MixerGrid::min_rows(columns)..=4 {
            grid.resize(columns, rows);
            assert!(grid.valid());
            assert_eq!(grid.cells.len(), columns * rows);
            assert!(grid.cells.iter().flatten().eq(&order));
        }
    }
}

#[test]
fn rows_fill_the_viewport_or_scroll_before_controls_overlap() {
    let mut grid = MixerGrid::default();
    assert_eq!(grid.row_heights(484.), [303., 142.]);
    grid.cells.swap(0, 8);
    assert_eq!(grid.row_heights(484.), [(484. - GAP) / 2.; 2]);
    grid.resize(4, 4);
    assert_eq!(grid.row_heights(484.), [200., 200., 200., 142.]);
    let heights = grid.row_heights(1000.);
    assert!((heights.iter().sum::<f32>() + GAP * 3. - 1000.).abs() < 0.001);
    for columns in 4..=8 {
        let row = box_at(21., 113., 948., 200.);
        let last = cell_rect(row, columns - 1, columns);
        assert!(last.width() >= 108.);
        assert!((last.right() - row.right()).abs() < 0.001);
    }
}

#[test]
fn grid_file_round_trip_replacement_and_invalid_data() {
    let path = std::env::temp_dir().join(format!("ondes-grid-{}.json", std::process::id()));
    let mut grid = MixerGrid::default();
    grid.save(&path).unwrap();
    grid.resize(6, 3);
    grid.cells.swap(3, 17);
    grid.save(&path).unwrap();
    assert_eq!(MixerGrid::read(&path).unwrap(), grid);
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, b"busy").unwrap();
    assert!(MixerGrid::default().save(&path).is_err());
    assert_eq!(fs::read(&tmp).unwrap(), b"busy");
    assert_eq!(MixerGrid::read(&path).unwrap(), grid);
    fs::remove_file(tmp).unwrap();
    let mut oversized = serde_json::to_vec(&grid).unwrap();
    oversized.resize(MAX_SETTINGS + 1, b' ');
    fs::write(&path, &oversized).unwrap();
    assert!(MixerGrid::read(&path).is_err());

    for bad_cell in [None, grid.cells[1], Some(Strip::Output(8))] {
        grid.cells[0] = bad_cell;
        fs::write(&path, serde_json::to_vec(&grid).unwrap()).unwrap();
        assert!(MixerGrid::read(&path).is_err());
    }
    grid.cells[0] = Some(Strip::Input(0));
    for columns in [0, 3, 5, 9] {
        grid.columns = columns;
        fs::write(&path, serde_json::to_vec(&grid).unwrap()).unwrap();
        assert!(MixerGrid::read(&path).is_err());
    }
    fs::write(&path, b"{").unwrap();
    assert!(MixerGrid::read(&path).is_err());
    fs::remove_file(path).unwrap();
}
