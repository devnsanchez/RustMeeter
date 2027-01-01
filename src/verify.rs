// Non-interactive checks never open a stream or send a MIDI message.
use crate::{
    audio, endpoints,
    midi::{self, Action, Decoder},
    profile::Profile,
};
use std::path::Path;
pub fn check(path: &Path, out: &Path) -> Result<(), String> {
    let mut profile = Profile::load(path)?;
    let names = audio::devices()?;
    let ports = midi::ports()?;
    profile.reconcile(&names.inputs, &names.outputs);
    let mut tested = Vec::new();
    for (n, b) in profile.bindings.iter().enumerate() {
        let mut d = Decoder::default();
        d.limit = profile.limit_midi;
        d.toggle_hardware = profile.toggle_hardware;
        let mut p = profile.clone();
        let press = [b.status, b.cc, 127];
        let release = [b.status, b.cc, 0];
        let mut expected = profile.clone();
        let a = b.action().ok_or_else(|| b.id.clone())?;
        let maximum = if profile.limit_midi { 0. } else { 12. };
        match a {
            Action::Gain(i) => expected.channels[i].gain = maximum,
            Action::Master(i) => expected.buses[i].gain = maximum,
            Action::Voice(i) => {
                if i < 2 {
                    expected.voice.amounts[1 - i] = 0;
                }
                expected.voice.amounts[i] = 127;
            }
            Action::VoicePower(on) => expected.voice.enabled = on,
            Action::Mute(i) => {
                expected.channels[i].mute = profile.toggle_hardware || !expected.channels[i].mute
            }
            Action::Solo(i) => {
                expected.channels[i].solo = profile.toggle_hardware || !expected.channels[i].solo
            }
            Action::BusMute(i) => {
                expected.buses[i].mute = profile.toggle_hardware || !expected.buses[i].mute
            }
            Action::BusMono(i) => {
                expected.buses[i].mono = profile.toggle_hardware || !expected.buses[i].mono
            }
            Action::Route(i, j) => {
                expected.channels[i].routes[j] =
                    profile.toggle_hardware || !expected.channels[i].routes[j]
            }
        }
        if d.apply(&mut p, press) != Some(n) || p != expected {
            return Err(format!("Erreur CC {}", b.cc));
        }
        let feedback = b.led(&p);
        let active = match a {
            Action::Mute(i) => Some(expected.channels[i].mute),
            Action::Solo(i) => Some(expected.channels[i].solo),
            Action::BusMute(i) => Some(expected.buses[i].mute),
            Action::BusMono(i) => Some(expected.buses[i].mono),
            Action::Route(i, j) => Some(expected.channels[i].routes[j]),
            Action::VoicePower(on) => Some(expected.voice.enabled == on),
            _ => None,
        };
        let led = active
            .filter(|_| b.feedback)
            .map(|on| [b.status, b.cc, if on { b.on } else { b.off }]);
        if feedback != led || (b.feedback && active.is_none()) {
            return Err(format!("État LED incorrect sur CC {}", b.cc));
        }
        d.apply(&mut p, release);
        match a {
            Action::Gain(i) => expected.channels[i].gain = -60.,
            Action::Master(i) => expected.buses[i].gain = -60.,
            Action::Voice(i) => expected.voice.amounts[i] = 0,
            Action::Mute(i) if profile.toggle_hardware => expected.channels[i].mute = false,
            Action::Solo(i) if profile.toggle_hardware => expected.channels[i].solo = false,
            Action::BusMute(i) if profile.toggle_hardware => expected.buses[i].mute = false,
            Action::BusMono(i) if profile.toggle_hardware => expected.buses[i].mono = false,
            Action::Route(i, j) if profile.toggle_hardware => {
                expected.channels[i].routes[j] = false
            }
            _ => {}
        }
        if p != expected {
            return Err(format!("Relâchement CC {}", b.cc));
        }
        tested.push(
            serde_json::json!({"cc":b.cc,"id":b.id,"action":b.description(&p),"feedback":feedback}),
        );
    }
    let plan = names.plan(&profile.inputs, &profile.outputs);
    let endpoints = endpoints::NAMES
        .iter()
        .zip(names.inventory.counts)
        .map(|(name, count)| serde_json::json!({"name": name, "matches": count, "detected": count == 1}))
        .collect::<Vec<_>>();
    let result = serde_json::json!({
        "korg_winrt_ports": midi::korg_winrt_ports(),
        "midi_input_warning": midi::input_warning(&ports.0, &profile.midi_in),
        "ports": ports, "inputs": names.inputs, "outputs": names.outputs,
        "resolved_in": profile.inputs, "resolved_out": profile.outputs,
        "ondes_endpoints": endpoints, "all_endpoints_detected": names.inventory.complete(),
        "physical_only": !names.inventory.complete(),
        "planned_inputs": plan.as_ref().ok().map(|p| &p.inputs),
        "planned_outputs": plan.as_ref().ok().map(|p| &p.outputs),
        "configured_path": plan.as_ref().is_ok_and(|p| p.has_path(&profile.channels,&profile.buses)),
        "plan_error": plan.as_ref().err(),
        "missing": profile.missing(&names.inputs,&names.outputs), "tested": tested
    });
    std::fs::write(out, serde_json::to_string_pretty(&result).unwrap()).map_err(|e| e.to_string())
}
