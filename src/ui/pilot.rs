//! RustPilot edits are consumed on the control thread, between the MIDI pull
//! and commit. Nothing here opens a GUI, injects inputs or runs in a callback.
use super::*;
use crate::profile::library::{self, Edit, Library};
use crate::{dsp::VOICE_NAMES, startup};
use serde_json::{Value, json};
use std::sync::LazyLock;

type Reply = Result<Value, String>;

#[derive(serde::Deserialize)]
struct Command {
    name: String,
    args: std::collections::BTreeMap<String, String>,
    write: bool,
}

static COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../rustpilot.json")).expect("Catalogue RustPilot")
});

// Check requests at the application boundary as well as in the CLI. This also
// validates nested changes in mix.batch against the same published schema.
fn validate(action: &str, args: &Value) -> Result<bool, String> {
    let cmd = COMMANDS
        .iter()
        .find(|c| c.name == action)
        .ok_or("Commande RustMeeter inconnue.")?;
    let fields = args.as_object().ok_or("Objet args attendu.")?;
    let mut matched = 0;
    for (field, kind) in &cmd.args {
        let name = field.trim_end_matches('?');
        let Some(v) = fields.get(name) else {
            if field.ends_with('?') {
                continue;
            }
            return Err(format!("Paramètre requis : {name}."));
        };
        let valid = match kind.as_str() {
            "string" => v
                .as_str()
                .is_some_and(|s| s.len() <= 2048 && !s.contains(char::is_control)),
            "integer" => v.is_u64(),
            "number" => v.is_number(),
            "boolean" => v.is_boolean(),
            "object" => v.is_object(),
            "array" => v.is_array(),
            _ => false,
        };
        if !valid {
            return Err(format!("Paramètre invalide : {name} ({kind})."));
        }
        matched += 1;
    }
    if matched != fields.len() {
        return Err("Paramètre inconnu.".into());
    }
    if cmd.args.contains_key("confirm") && args["confirm"] != true {
        return Err("Action à confirmer avec confirm=true.".into());
    }
    Ok(cmd.write)
}

fn integer(value: &Value, low: u64, high: u64) -> Result<usize, String> {
    value
        .as_u64()
        .filter(|n| (low..=high).contains(n))
        .map(|n| n as usize)
        .ok_or_else(|| format!("Entier entre {low} et {high} attendu."))
}

fn bus(args: &Value) -> Result<usize, String> {
    BUS.iter()
        .position(|&b| args["bus"] == b)
        .ok_or_else(|| "Bus A1–A5 ou B1–B3 attendu.".into())
}

fn gain(args: &Value, name: &str, min: f64, max: f64, current: f32) -> Result<f32, String> {
    let Some(value) = args.get(name) else {
        return Ok(current);
    };
    value
        .as_f64()
        .filter(|v| (min..=max).contains(v))
        .map(|v| v as f32)
        .ok_or_else(|| format!("{name} doit être compris entre {min} et {max}."))
}

fn voice_state(p: &Profile) -> Value {
    json!({"enabled":p.voice.enabled, "effects":VOICE_NAMES, "amounts":p.voice.amounts})
}

fn mix_state(p: &Profile) -> Value {
    json!({"name":p.name,"labels":p.labels,"inputs":p.inputs,"outputs":p.outputs,
        "channels":p.channels,"bus_names":BUS,"buses":p.buses,"voice":voice_state(p)})
}

fn profile_command(path: &std::path::Path, mix: &Profile, action: &str, a: &Value) -> Reply {
    let mut library = Library::read(path)?;
    if action != "profile.list" {
        let name = a["name"].as_str().ok_or("Nom du profil attendu.")?;
        let edit = match action {
            "profile.create" => Edit::Create(name, mix),
            "profile.replace" => Edit::Replace(name, mix),
            "profile.delete" => Edit::Delete(name),
            _ => return Err("Commande de profil inconnue.".into()),
        };
        library.apply(path, edit)?;
    }
    Ok(json!({"profiles":library.names().collect::<Vec<_>>(), "profile":mix.name}))
}

fn change_mix(p: &mut Profile, action: &str, a: &Value) -> Reply {
    let i = || integer(&a["input"], 1, 8).map(|v| v - 1);
    match action {
        "mix.set" => {
            if a.as_object().is_none_or(|o| o.len() < 2) {
                return Err("Précise le réglage de la piste.".into());
            }
            let i = i()?;
            let mut c = p.channels[i];
            c.gain = gain(a, "gain", -60., 12., c.gain)?;
            c.pan = gain(a, "pan", -1., 1., c.pan)?;
            c.gate = gain(a, "gate", -80., -10., c.gate)?;
            c.comp = gain(a, "comp", 0., 1., c.comp)?;
            c.mono = a["mono"].as_bool().unwrap_or(c.mono);
            c.mute = a["mute"].as_bool().unwrap_or(c.mute);
            c.solo = a["solo"].as_bool().unwrap_or(c.solo);
            if let Some(routes) = a.get("routes") {
                c.routes = serde_json::from_value(routes.clone())
                    .map_err(|_| "Huit envois booléens attendus.")?;
            }
            if let Some(label) = a["label"].as_str() {
                if label.trim().is_empty() || label.chars().count() > 20 {
                    return Err("Le nom doit contenir 1 à 20 caractères.".into());
                }
                p.labels[i] = label.trim().into();
            }
            p.channels[i] = c;
            Ok(json!({"input":i+1, "label":p.labels[i], "channel":c}))
        }
        "bus.set" => {
            if a.as_object().is_none_or(|o| o.len() < 2) {
                return Err("Précise le réglage de la sortie.".into());
            }
            let j = bus(a)?;
            let b = &mut p.buses[j];
            b.gain = gain(a, "gain", -60., 12., b.gain)?;
            b.mono = a["mono"].as_bool().unwrap_or(b.mono);
            b.mute = a["mute"].as_bool().unwrap_or(b.mute);
            Ok(json!({"bus":BUS[j],"settings":b}))
        }
        "route.set" => {
            let (i, j) = (i()?, bus(a)?);
            p.channels[i].routes[j] = a["enabled"].as_bool().ok_or("enabled manquant.")?;
            Ok(a.clone())
        }
        "voice.set" => {
            if a.get("effect").is_some() || a.get("amount").is_some() {
                let idx = integer(&a["effect"], 1, 6)? - 1;
                p.voice.set(idx, integer(&a["amount"], 0, 127)? as u8);
            } else if a.get("enabled").is_none() {
                return Err("Indique enabled ou effect et amount.".into());
            }
            p.voice.enabled = a["enabled"].as_bool().unwrap_or(p.voice.enabled);
            Ok(voice_state(p))
        }
        "voice.reset" => {
            p.voice = Default::default();
            Ok(voice_state(p))
        }
        _ => Err("Ce réglage ne fait pas partie du mix.".into()),
    }
}

fn batch(p: &mut Profile, changes: &Value) -> Reply {
    let list = changes
        .as_array()
        .filter(|l| (1..=128).contains(&l.len()))
        .ok_or("Attendu 1 à 128 réglages.")?;
    let mut draft = p.clone();
    for (n, item) in list.iter().enumerate() {
        let mut step = || -> Reply {
            if item.as_object().is_none_or(|o| o.len() != 2) {
                return Err("Objet action et args attendu.".into());
            }
            let action = item["action"].as_str().ok_or("Action absente.")?;
            validate(action, &item["args"])?;
            change_mix(&mut draft, action, &item["args"])
        };
        step().map_err(|e| format!("Réglage n°{} : {e}", n + 1))?;
    }
    *p = draft;
    Ok(mix_state(p))
}

fn assign_device(p: &mut Profile, devices: &audio::Devices, args: &Value) -> Reply {
    let name = args["device"].as_str().ok_or("Nom attendu.")?;
    let (slot, slots, available, input) = match (args.get("input"), args.get("bus")) {
        (Some(i), None) => (integer(i, 1, 8)? - 1, &mut p.inputs, &devices.inputs, true),
        (None, Some(_)) => (bus(args)?, &mut p.outputs, &devices.outputs, false),
        _ => return Err("Précise une seule entrée ou sortie.".into()),
    };
    if !name.is_empty() {
        if !available.iter().any(|d| d == name) {
            return Err("Périphérique absent de devices.list.".into());
        }
        let id = endpoints::identify(name);
        if (input && id == Some(endpoints::MIC))
            || (id == Some(endpoints::SEND) && (input || slot != 5))
        {
            return Err(
                "RustMeeter Micro B1 est externe. RustMeeter Send B1 est réservé au bus B1.".into(),
            );
        }
        if slots
            .iter()
            .enumerate()
            .any(|(i, d)| i != slot && d.as_deref() == Some(name))
        {
            return Err("Ce périphérique est déjà affecté.".into());
        }
    }
    slots[slot] = (!name.is_empty()).then(|| name.to_owned());
    Ok(args.clone())
}

fn patch_preferences(
    p: settings::Preferences,
    changes: &Value,
) -> Result<settings::Preferences, String> {
    fn merge(target: &mut Value, updates: &Value) -> Result<(), String> {
        let fields = updates
            .as_object()
            .filter(|obj| !obj.is_empty())
            .ok_or("Objet de préférences non vide attendu.")?;
        for (k, v) in fields {
            let field = target
                .get_mut(k)
                .ok_or_else(|| format!("Préférence inconnue : {k}."))?;
            if field.is_object() {
                merge(field, v)?;
            } else if (field.is_boolean() && v.is_boolean()) || (field.is_string() && v.is_string())
            {
                *field = v.clone();
            } else {
                return Err(format!("Valeur incorrecte pour {k}."));
            }
        }
        Ok(())
    }
    let mut draft = json!(p);
    merge(&mut draft, changes)?;
    serde_json::from_value(draft).map_err(|e| e.to_string())
}

fn set_midi(p: &mut Profile, linked: bool, args: &Value) -> Result<(), String> {
    let fields = args
        .as_object()
        .filter(|o| !o.is_empty())
        .ok_or("Indique au moins une option MIDI.")?;
    if linked
        && fields
            .keys()
            .any(|k| !matches!(k.as_str(), "show_midi_volume" | "show_midi_routes"))
    {
        return Err("Déconnecte le MIDI avant de modifier ce réglage.".into());
    }
    if let Some(name) = args["midi_in"].as_str() {
        p.midi_in = name.trim().into();
    }
    if let Some(name) = args["midi_out"].as_str() {
        p.midi_out = name.trim().into();
    }
    p.led_feedback = args["led_feedback"].as_bool().unwrap_or(p.led_feedback);
    p.toggle_hardware = args["toggle_hardware"]
        .as_bool()
        .unwrap_or(p.toggle_hardware);
    p.limit_midi = args["limit_midi"].as_bool().unwrap_or(p.limit_midi);
    p.show_midi_routes = args["show_midi_routes"]
        .as_bool()
        .unwrap_or(p.show_midi_routes);
    p.show_midi_volume = args["show_midi_volume"]
        .as_bool()
        .unwrap_or(p.show_midi_volume);
    Ok(())
}

fn bind_midi(p: &mut Profile, args: &Value) -> Reply {
    let id = args["id"].as_str().ok_or("Identifiant MIDI attendu.")?;
    let cc = integer(&args["cc"], 0, 127)? as u8;
    let status = 0xaf + integer(&args["channel"], 1, 16)? as u8;
    let existing = p.bindings.iter().find(|b| b.id == id);
    let value = |key: &str, default: u8| {
        args.get(key)
            .map_or(Ok(default), |v| integer(v, 0, 127).map(|i| i as u8))
    };
    let binding = midi::Binding {
        id: id.into(),
        status,
        cc,
        feedback: args["feedback"]
            .as_bool()
            .unwrap_or_else(|| existing.is_some_and(|b| b.feedback)),
        on: value("on", existing.map_or(127, |b| b.on))?,
        off: value("off", existing.map_or(0, |b| b.off))?,
    };
    if binding.action().is_none() || id.len() > 32 {
        return Err("Identifiant MIDI inconnu.".into());
    }
    if p.bindings.iter().any(|b| {
        b.id != id && ((b.status == status && b.cc == cc) || b.action() == binding.action())
    }) {
        return Err("Cette commande ou ce CC est déjà affecté.".into());
    }
    if p.bindings.iter().filter(|b| b.id == id).count() > 1 {
        return Err("Plusieurs affectations pour ce même identifiant.".into());
    }
    let response = json!(binding);
    if let Some(b) = p.bindings.iter_mut().find(|b| b.id == id) {
        if *b == binding {
            return Ok(response);
        }
        *b = binding;
    } else {
        p.bindings.push(binding);
    }
    p.custom_bindings = true;
    Ok(response)
}
impl Console {
    fn pilot_state(&self) -> Value {
        let (opened, sending) = self.opened_and_sending();
        json!({
            "profile":self.mix.name, "dirty":self.session.dirty(&self.mix),
            "opened_inputs":opened, "b1_routes_enabled":sending,
            "updates":{
                "status":self.updates.status(),
                "latest":self.updates.latest,
                "installed":self.updates.installed,
                "error":self.updates.error,
                "available":self.updates.offer.is_some()
            },
            "autosave_error":self.session.error,
            "audio_pending":self.login.audio_pending(),
            "auto_mix_attempts":self.login.audio_attempts(),
            "auto_mix_starts":self.login.audio_starts(),
            "send_b1_blocks":self.engine.as_ref().and_then(audio::Engine::send_blocks),
            "renamed_endpoints":self.name_migration.as_ref().and_then(|r| r.as_ref().ok()),
            "rename_warning":self.name_migration.as_ref().and_then(|r| r.as_ref().err()),
            "running":self.engine.is_some(), "physical_only":self.engine.is_some() && self.physical_only,
            "driver":self.driver.as_ref().is_some_and(ondes_pilote::Driver::active),
            "devices_complete":self.devices.inventory.complete(),
            "midi_requested":self.link.is_some(),"midi_connected":self.link.as_ref().is_some_and(|l| l.connected),
            "voice_enabled":self.mix.voice.enabled,"message":self.message,
            "startup_warning":self.login.status(),"driver_error":self.driver_error,
            "enumeration_error":self.enumeration_error, "page":self.page
        })
    }

    fn pilot_midi(&self) -> Value {
        let p = &self.mix;
        let link = self.link.as_ref();
        json!({
            "midi_in":p.midi_in,"midi_out":p.midi_out,"limit_midi":p.limit_midi,
            "toggle_hardware":p.toggle_hardware,"led_feedback":p.led_feedback,
            "show_midi_volume":p.show_midi_volume,"show_midi_routes":p.show_midi_routes,
            "bindings":p.bindings,"learning":self.shortcuts.is_some(),
            "requested":link.is_some(), "pending":self.login.midi_pending(),
            "connected":link.is_some_and(|l| l.connected),"last":link.map(|l| &l.last),
            "isolated":link.is_some_and(|l| l.isolated),
            "warning":link.map(|l| &l.warning), "led_count":link.map(|l| l.led_count),
            "connections":link.map(|l| l.connections)
        })
    }

    fn pilot_devices(&self) -> Value {
        json!({"inputs":self.devices.inputs, "outputs":self.devices.outputs,
            "selected_inputs":self.mix.inputs,"selected_outputs":self.mix.outputs,
            "endpoints":endpoints::NAMES, "counts":self.devices.inventory.counts,
            "complete":self.devices.inventory.complete(),"error":self.enumeration_error,
            "driver_error":self.driver_error})
    }

    fn pilot_audio(&mut self, action: &str, a: &Value) -> Reply {
        if action == "audio.stop" {
            self.login.cancel_audio();
            self.engine = None;
            self.confirm_start = false;
            self.message.clear();
            return Ok(self.pilot_state());
        }
        if action == "audio.start" {
            if self.engine.is_some() {
                return Ok(self.pilot_state());
            }
            self.refresh();
        }
        if let Some(e) = &self.enumeration_error {
            return Err(e.clone());
        }
        let plan = self.devices.plan(&self.mix.inputs, &self.mix.outputs)?;
        if action == "audio.plan" {
            return Ok(
                json!({"inputs":plan.inputs, "outputs":plan.outputs,"physical_only":plan.physical_only,
                "has_path":plan.has_path(&self.mix.channels,&self.mix.buses)}),
            );
        }
        if plan.physical_only && a["physical_only"] != true {
            return Err(
                "Pilote incomplet. Vérifie audio.plan avant d’autoriser physical_only=true.".into(),
            );
        }
        self.login.cancel_audio();
        self.start(&plan);
        if self.engine.is_none() {
            return Err(self.message.clone());
        }
        Ok(self.pilot_state())
    }

    pub(super) fn pilot_command(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        action: &str,
        a: &Value,
    ) -> Reply {
        let write = validate(action, a)?;
        if self.closing {
            return Err("Fermeture de RustMeeter en cours.".into());
        }
        if write {
            if self.other_dialog_open() && action != "audio.stop" {
                return Err("Une modification est déjà ouverte dans RustMeeter.".into());
            }
            ctx.request_repaint();
        }
        match action {
            "state" => Ok(self.pilot_state()),
            "mix.get" => Ok(mix_state(&self.mix)),
            "mix.levels" => Ok(
                json!({"inputs":self.input_levels,"outputs":self.output_levels,"running":self.engine.is_some()}),
            ),
            "voice.get" => Ok(voice_state(&self.mix)),
            "mix.batch" => batch(&mut self.mix, &a["changes"]),
            "mix.set" | "bus.set" | "route.set" | "voice.set" | "voice.reset" => {
                change_mix(&mut self.mix, action, a)
            }
            "audio.plan" | "audio.start" | "audio.stop" => self.pilot_audio(action, a),
            "devices.list" => Ok(self.pilot_devices()),
            "devices.refresh" | "devices.set" => {
                if self.engine.is_some() {
                    return Err("Arrête le mix avant de changer les périphériques.".into());
                }
                if action == "devices.set" {
                    assign_device(&mut self.mix, &self.devices, a)?;
                } else {
                    self.refresh();
                    if let Some(e) = &self.enumeration_error {
                        return Err(e.clone());
                    }
                }
                Ok(self.pilot_devices())
            }
            "apps.list" => Ok(self.applications.pilot_state()),
            "apps.refresh" => {
                self.applications.refresh();
                Ok(json!({"queued":true}))
            }
            "apps.route" => {
                self.applications.pilot_route(
                    a["id"].as_str().ok_or("ID attendu.")?,
                    a["destination"].as_str().ok_or("Destination attendue.")?,
                )?;
                Ok(json!({"queued":true,"id":a["id"],"destination":a["destination"]}))
            }
            "midi.ports" => {
                let (inputs, outputs) = midi::ports()?;
                Ok(json!({"inputs":inputs,"outputs":outputs}))
            }
            "midi.get" => Ok(self.pilot_midi()),
            "midi.set" => {
                set_midi(&mut self.mix, self.link.is_some(), a)?;
                Ok(self.pilot_midi())
            }
            "midi.bind" => {
                if self.link.is_some() {
                    return Err("Déconnecte le MIDI avant de changer ses commandes.".into());
                }
                bind_midi(&mut self.mix, a)
            }
            "midi.connect" => {
                self.connect_midi()?;
                self.login.cancel_midi();
                Ok(self.pilot_midi())
            }
            "midi.disconnect" => {
                self.login.cancel_midi();
                if self.link.is_some() {
                    self.toggle_link();
                }
                Ok(self.pilot_midi())
            }
            "midi.reconnect" => {
                self.link
                    .as_ref()
                    .ok_or("Demande d’abord midi.connect.")?
                    .reconnect();
                Ok(json!({"queued":true}))
            }
            "profile.save" => {
                self.session.save(&self.mix)?;
                self.message = "Session enregistrée.".into();
                Ok(self.pilot_state())
            }
            "profile.list" | "profile.create" | "profile.replace" | "profile.delete" => {
                profile_command(&library::path(), &self.mix, action, a)
            }
            "profile.load" => {
                self.reload_mix(a["profile"].as_str().ok_or("Nom du profil attendu.")?)?;
                Ok(self.pilot_state())
            }
            "prefs.get" => Ok(self.settings.pilot_state()),
            "prefs.set" | "prefs.reset" | "prefs.undo" => {
                let prefs = match action {
                    "prefs.reset" => settings::Preferences::default(),
                    "prefs.undo" => self.settings.previous()?,
                    _ => patch_preferences(self.settings.prefs, &a["changes"])?,
                };
                if !prefs.close_to_tray
                    && self.settings.prefs.close_to_tray
                    && self.desktop.hidden()
                {
                    return Err("RustMeeter est masqué. Garde son icône active pour préserver l’accès à l’application.".into());
                }
                self.pilot_preferences(ctx, frame, prefs, action == "prefs.undo")?;
                Ok(self.settings.pilot_state())
            }
            "grid.get" => Ok(self.grid.pilot_state()),
            "grid.set" | "grid.reset" => {
                let grid = if action == "grid.reset" {
                    grid::MixerGrid::default()
                } else {
                    grid::MixerGrid::from_pilot(
                        integer(&a["columns"], 4, 8)?,
                        a["cells"].as_array().ok_or("Cases attendues.")?,
                    )?
                };
                grid.persist()?;
                self.grid = grid;
                Ok(self.grid.pilot_state())
            }
            "startup.get" => Ok(json!({"enabled":startup::enabled()?})),
            "startup.set" => {
                let enabled = a["enabled"].as_bool().ok_or("État attendu.")?;
                self.settings.change_startup(enabled)?;
                Ok(json!({"enabled":enabled}))
            }
            "quit" => {
                if self.session.dirty(&self.mix) && a["discard"] != true {
                    return Err("Session modifiée. Utilise profile.save ou discard=true.".into());
                }
                self.exit_now(ctx);
                Ok(json!({"closing":true}))
            }
            _ => Err("Commande RustMeeter non prise en charge.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::OpenOptions,
        io::{Read, Write},
        thread,
    };

    #[test]
    fn contract_rejects_mistakes_and_missing_consent() {
        let names = COMMANDS
            .iter()
            .map(|c| &c.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names.len(), COMMANDS.len());
        assert_eq!(validate("state", &json!({})), Ok(false));
        assert_eq!(validate("profile.list", &json!({})), Ok(false));
        assert_eq!(validate("profile.save", &json!({})), Ok(true));
        assert_eq!(validate("profile.create", &json!({"name":"Jeu"})), Ok(true));
        assert_eq!(
            validate("profile.load", &json!({"profile":"Jeu","confirm":true})),
            Ok(true)
        );
        assert_eq!(validate("audio.start", &json!({"confirm":true})), Ok(true));
        for (command, args) in [
            ("profile.create", json!({"name":"Jeu","path":"fichier"})),
            ("profile.replace", json!({"name":"Jeu"})),
            ("profile.delete", json!({"name":"Jeu","confirm":false})),
            ("profile.load", json!({"profile":"Jeu"})),
            ("audio.start", json!({})),
            ("quit", json!({"confirm":false})),
            ("state", json!({"path":"x"})),
            ("mix.set", json!({"input":2,"mute":"false"})),
            ("mix.set", json!({"input":2,"label":"line\nfeed"})),
            ("other", json!({})),
        ] {
            assert!(validate(command, &args).is_err());
        }
    }

    #[test]
    fn named_profiles_via_pilot_leave_the_current_session_alone() {
        let path =
            std::env::temp_dir().join(format!("rm-pilot-profiles-{}.json", std::process::id()));
        let mut mix = Profile::default();
        let create = json!({"name":"Studio"});
        let confirmed = json!({"name":"Studio","confirm":true});
        let reply = profile_command(&path, &mix, "profile.create", &create).unwrap();
        assert_eq!(reply["profile"], mix.name);
        assert_eq!(reply["profiles"], json!(["Studio"]));
        assert!(profile_command(&path, &mix, "profile.create", &create).is_err());
        mix.channels[0].gain = -9.;
        profile_command(&path, &mix, "profile.replace", &confirmed).unwrap();
        let saved = Library::read(&path).unwrap().load("Studio").unwrap();
        assert_eq!(saved.channels[0].gain, -9.);
        profile_command(&path, &mix, "profile.delete", &confirmed).unwrap();
        let reply = profile_command(&path, &mix, "profile.list", &json!({})).unwrap();
        assert_eq!(reply["profiles"], json!([]));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn batch_commits_all_or_nothing_including_voice_exclusion() {
        let mut p = Profile::default();
        let initial = p.clone();
        let mut changes = json!([
            {"action":"mix.set","args":{"input":1,"mute":true,"label":"Micro","gain":-2.5,"gate":-20,"comp":0.4,"pan":1}},
            {"action":"bus.set","args":{"bus":"B1","gain":-9.0}},
            {"action":"route.set","args":{"input":1,"bus":"B1","enabled":true}},
            {"action":"voice.set","args":{"enabled":true,"effect":1,"amount":65}},
            {"action":"voice.set","args":{"effect":2,"amount":128}}
        ]);
        assert!(batch(&mut p, &changes).is_err());
        assert_eq!(p, initial);
        changes[4]["args"]["amount"] = json!(127);
        let reply = batch(&mut p, &changes).unwrap();
        assert_eq!(reply["voice"]["enabled"], true);
        assert!(p.channels[0].mute && p.channels[0].routes[5]);
        assert_eq!(p.buses[5].gain, -9.);
        assert_eq!(p.voice.amounts, [0, 127, 0, 0, 0, 0]);
        assert!(batch(&mut p, &json!([{"action":"quit","args":{"confirm":true}}])).is_err());
    }

    #[test]
    fn invalid_ranges_labels_routes_and_midi_edits_are_atomic() {
        let mut p = Profile::load(std::path::Path::new("Patou.json")).unwrap();
        let before = p.clone();
        for patch in [
            json!({"input":0,"gain":1}),
            json!({"input":9,"solo":true}),
            json!({"input":1,"gain":13}),
            json!({"input":1,"mute":false,"routes":[true]}),
            json!({"input":1,"mute":false,"label":" "}),
        ] {
            assert!(change_mix(&mut p, "mix.set", &patch).is_err());
        }
        let cc = p.bindings[0].cc;
        let id = p.bindings[1].id.clone();
        assert!(bind_midi(&mut p, &json!({"id":id,"channel":1,"cc":cc})).is_err());
        assert!(
            set_midi(
                &mut p,
                true,
                &json!({"midi_in":"x","show_midi_volume":false})
            )
            .is_err()
        );
        assert_eq!(p, before);
        bind_midi(&mut p, &json!({"id":id,"channel":16,"cc":127})).unwrap();
        assert_eq!(p.bindings[1].status, 191);
        assert_eq!(p.bindings.len(), before.bindings.len());
    }

    #[test]
    fn device_selection_reserves_virtual_microphone_and_send() {
        let mut p = Profile::default();
        let devices = audio::Devices {
            inputs: vec![endpoints::MIC.into(), "Micro".into()],
            outputs: vec![endpoints::SEND.into()],
            ..Default::default()
        };
        for args in [
            json!({"input":1,"device":endpoints::MIC}),
            json!({"bus":"A1","device":endpoints::SEND}),
            json!({"input":1,"device":"unknown"}),
        ] {
            assert!(assign_device(&mut p, &devices, &args).is_err());
        }
        assign_device(
            &mut p,
            &devices,
            &json!({"bus":"B1","device":endpoints::SEND}),
        )
        .unwrap();
        assign_device(&mut p, &devices, &json!({"input":1,"device":"Micro"})).unwrap();
        assert!(assign_device(&mut p, &devices, &json!({"input":2,"device":"Micro"})).is_err());
        assert_eq!(p.outputs[5].as_deref(), Some(endpoints::SEND));
    }

    #[test]
    fn preferences_and_grid_preserve_untouched_fields() {
        let prefs = settings::Preferences::default();
        let patched = patch_preferences(
            prefs,
            &json!({"home":"Midi","auto_mix":false,"notifications":{"icons":false}}),
        )
        .unwrap();
        assert_eq!(patched.home, Page::Midi);
        assert!(!patched.auto_mix && patched.auto_midi);
        assert!(!patched.notifications.icons && patched.notifications.fade);
        assert!(patch_preferences(prefs, &json!({"notifications":{"typo":false}})).is_err());
        assert!(patch_preferences(prefs, &json!({"theme":"other"})).is_err());
        let grid = grid::MixerGrid::default();
        let mut data = grid.pilot_state();
        let cells = data["cells"].as_array_mut().unwrap();
        assert_eq!(grid::MixerGrid::from_pilot(8, cells).unwrap(), grid);
        cells.swap(0, 12);
        assert_ne!(grid::MixerGrid::from_pilot(8, cells).unwrap(), grid);
        cells[0] = cells[1].clone();
        assert!(grid::MixerGrid::from_pilot(8, cells).is_err());
    }

    // Only expose changes on a temporary in-memory test profile, never a live
    // console. This exercises the real pipe, wakeup, response and acknowledgement.
    #[test]
    fn local_transport_edits_a_disposable_mix_without_opening_devices() {
        use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
        let pid = std::process::id();
        let mut session = 0;
        // SAFETY: the session ID is written into a live u32 for this process.
        unsafe { ProcessIdToSessionId(pid, &mut session) }.unwrap();
        let name: &'static str = Box::leak(format!("rustmeeter-test-{pid}").into_boxed_str());
        let (wake, receiver) = std::sync::mpsc::channel();
        let server = crate::rustpilot::start(name, move || {
            let _ = wake.send(());
        });
        let client = thread::spawn(move || {
            let path = format!(r"\\.\pipe\RustPilot.v1.{session}.{name}");
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut pipe = loop {
                match OpenOptions::new().read(true).write(true).open(&path) {
                    Ok(pipe) => break pipe,
                    Err(e) if Instant::now() >= deadline => panic!("{e}"),
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            };
            let request =
                json!({"action":"mix.set","args":{"input":4,"mute":true,"gain":-24.5}}).to_string();
            pipe.write_all(&(request.len() as u32).to_le_bytes())
                .unwrap();
            pipe.write_all(request.as_bytes()).unwrap();
            let mut header = [0; 4];
            pipe.read_exact(&mut header).unwrap();
            let size = u32::from_le_bytes(header) as usize;
            assert!(size < 4096);
            let mut response = vec![0; size];
            pipe.read_exact(&mut response).unwrap();
            pipe.write_all(&[1]).unwrap();
            serde_json::from_slice::<Value>(&response).unwrap()
        });
        let mut mix = Profile::default();
        receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        server.poll(|action, args| {
            validate(action, args)?;
            change_mix(&mut mix, action, args)
        });
        let reply = client.join().unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["data"]["input"], 4);
        assert!(mix.channels[3].mute);
        assert_eq!(mix.channels[3].gain, -24.5);
    }
}
