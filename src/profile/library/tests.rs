use super::*;
use std::fs;

fn with_library(case: &str, test: impl FnOnce(&Path)) {
    let dir = std::env::temp_dir().join(format!("rm-profiles-{case}-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("Profils.json");
    test(&path);
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn snapshot_keeps_korg_routes_and_voice_knobs_without_changing_the_live_mix() {
    with_library("korg", |path| {
        let mut mix = Profile::load(Path::new("Patou.json")).unwrap();
        mix.bindings[0].status = 177;
        mix.channels[3].routes[5] = true;
        mix.buses[5].gain = -6.5;
        mix.inputs[0] = Some("Micro USB".into());
        mix.voice.set(2, 93);
        mix.voice.enabled = true;
        let mut expected = mix.clone();
        let mut library = Library::read(path).unwrap();
        library.apply(path, Edit::Create("  Jeu  ", &mix)).unwrap();
        assert_eq!(mix, expected);

        expected.name = "Jeu".into();
        expected.voice.enabled = false;
        assert_eq!(library.load("jeu").unwrap(), expected);
        mix.channels[3].routes[5] = false;
        assert_eq!(Library::read(path).unwrap().load("Jeu").unwrap(), expected);
    });
}

#[test]
fn names_are_unique_and_replacement_and_deletion_only_affect_the_target() {
    with_library("edits", |path| {
        let mut library = Library::default();
        let mut mix = Profile::default();
        library.apply(path, Edit::Create("Écho", &mix)).unwrap();
        library.apply(path, Edit::Create("Appel", &mix)).unwrap();
        assert_eq!(library.names().collect::<Vec<_>>(), ["Appel", "Écho"]);
        let original = fs::read(path).unwrap();
        let long = "é".repeat(NAME_LIMIT + 1);
        for name in [" ", "a\nb", "  PATOU ", "Session", " éCHO ", &long] {
            assert!(library.apply(path, Edit::Create(name, &mix)).is_err());
        }
        assert!(library.new_name(&"é".repeat(NAME_LIMIT)).is_ok());
        assert_eq!(fs::read(path).unwrap(), original);

        mix.channels[0].gain = -21.;
        library.apply(path, Edit::Replace("ÉCHO", &mix)).unwrap();
        let mut library = Library::read(path).unwrap();
        let updated = library.load("Écho").unwrap();
        assert_eq!(updated.name, "Écho");
        assert_eq!(updated.channels[0].gain, -21.);
        assert_eq!(library.load("Appel").unwrap().channels[0].gain, 0.);
        library.apply(path, Edit::Delete("Appel")).unwrap();
        let saved = Library::read(path).unwrap();
        assert!(saved.load("Appel").is_err());
        assert_eq!(saved.load("Écho").unwrap(), updated);
    });
}

#[test]
fn stale_confirmation_cannot_delete_a_profile_modified_under_the_same_name() {
    with_library("stale", |path| {
        let mut old = Library::default();
        let mut mix = Profile::default();
        old.apply(path, Edit::Create("Jeu", &mix)).unwrap();
        let mut current = Library::read(path).unwrap();
        mix.channels[0].gain = -12.;
        current.apply(path, Edit::Replace("Jeu", &mix)).unwrap();
        assert!(old.apply(path, Edit::Delete("Jeu")).is_err());
        assert_eq!(old.load("Jeu").unwrap().channels[0].gain, 0.);
        assert!(Library::read(path).unwrap() == current);
    });
}

#[test]
fn unreadable_or_invalid_profiles_are_never_overwritten() {
    with_library("invalid", |path| {
        let mut library = Library::default();
        let mut mix = Profile::default();
        mix.channels[0].gain = 13.;
        assert!(library.apply(path, Edit::Create("Jeu", &mix)).is_err());
        assert!(!path.exists());
        let invalid = serde_json::json!({"profiles": [mix]});
        let mix = Profile::default();
        let duplicate = serde_json::json!({"profiles": [mix, mix]});
        for data in ["{".into(), invalid.to_string(), duplicate.to_string()] {
            fs::write(path, &data).unwrap();
            assert!(Library::read(path).is_err());
            assert!(library.apply(path, Edit::Create("Jeu", &mix)).is_err());
            assert_eq!(fs::read_to_string(path).unwrap(), data);
        }
    });
}

#[test]
fn failed_write_preserves_the_list_and_the_previous_file() {
    with_library("write", |path| {
        let mut library = Library::default();
        let mix = Profile::default();
        library.apply(path, Edit::Create("Jeu", &mix)).unwrap();
        let original = fs::read(path).unwrap();
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, "busy").unwrap();
        assert!(library.apply(path, Edit::Delete("Jeu")).is_err());
        assert!(library.load("Jeu").is_ok());
        assert_eq!(fs::read(path).unwrap(), original);
        assert_eq!(fs::read_to_string(&tmp).unwrap(), "busy");
        fs::remove_file(tmp).unwrap();
    });
}
