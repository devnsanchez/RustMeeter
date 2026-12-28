"""Importe un profil Potato sans modifier Voicemeeter ni ouvrir les ports MIDI."""

import argparse
from copy import deepcopy
import ctypes as ct
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import time
import xml.etree.ElementTree as ET


ROUTES = ("A1", "A2", "A3", "A4", "A5", "B1", "B2", "B3")
XML_ROUTES = ("busa", "busa2", "busa3", "busa4", "busa5", "busb", "busb2", "busb3")
LABELS = ("Micro", "Ligne", "Entrée 3", "Entrée 4", "Entrée 5", "MASTER", "AUX", "EXTRA")


def latest_xml():
    today = Path.home() / "Documents/Voicemeeter/VoicemeeterPotato_TodaySettings.xml"
    default = Path(os.environ.get("APPDATA", Path.home() / "AppData/Roaming")) / "VoiceMeeterPotatoDefault.xml"
    files = [p for p in (today, default) if p.is_file()]
    if not files:
        raise FileNotFoundError("Profil Potato introuvable. Préciser le chemin avec --xml.")
    return max(files, key=lambda p: p.stat().st_mtime_ns)


def device_name(name):
    name = name.strip()
    return None if name in ("", "-") else name


def gain_limit():
    if sys.platform == "win32":
        import winreg
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, r"VB-Audio\VoiceMeeter") as key:
                return bool(winreg.QueryValueEx(key, "LimitRemoteGain")[0])
        except OSError:
            pass
    print("Limite MIDI inconnue, plafond de 0 dB retenu.", file=sys.stderr)
    return True


def binding(item):
    status = int(item.get("b1", "00"), 16)
    if not status or item.get("disabled") == "1":
        return None
    cc = int(item.attrib["b2"], 16)
    on, off = int(item.get("feedOn", "127")), int(item.get("feedOff", "0"))
    if (status >> 4 != 0xB or not all(0 <= n < 128 for n in (cc, on, off))
            or any(item.get(k, "0") != "0" for k in ("coder", "ptt", "omni"))):
        print(f"Commande MIDI non prise en charge : {item.get('id')}", file=sys.stderr)
        return None
    # b3 est la valeur du contrôle pendant l'apprentissage, pas son identifiant.
    return {"id": item.attrib["id"], "status": status, "cc": cc,
            "feedback": item.get("feed1") == "1", "on": on, "off": off}


def read_xml(path):
    root = ET.parse(path).getroot()
    devices = root.find("VoiceMeeterDeviceConfiguration")
    params = root.find("VoiceMeeterParameters")
    midi = root.find("VoiceMeeterMidiMap")
    if devices is None or params is None or midi is None:
        raise ValueError("Configuration Potato incomplète.")

    def device(tag, index):
        node = devices.find(f"{tag}[@index='{index}']")
        return device_name(node.get("name", "")) if node is not None else None

    def mix(tag, i):
        # Plusieurs lignes ont le même index. La ligne principale porte dblevel.
        node = params.find(f"{tag}[@index='{i}'][@dblevel]")
        if node is None:
            raise ValueError(f"{tag} {i} absent du profil.")
        values = node.attrib
        data = {"gain": float(values["dblevel"]), "mute": values["mute"] == "1",
                "mono": values["mono"] == "1"}
        if tag == "Strip":
            data.update(pan=0.0, solo=values["solo"] == "1", gate=-80.0, comp=0.0,
                        routes=[values[key] == "1" for key in XML_ROUTES])
            if any(float(values.get(f"layer{j}", data["gain"])) != data["gain"] for j in range(1, 9)):
                print(f"Tranche {i} : gain global uniquement, niveaux par bus différents.", file=sys.stderr)
        return data

    label_keys = [f"LabelStrip{i}" for i in range(1, 6)] + [f"LabelVirtualStrip{i}" for i in range(1, 4)]
    return {
        "name": midi.findtext("MidiMapName", "").strip() or "Potato",
        "midi_in": device("MIDIDevIn", 1) or "",
        "midi_out": device("MIDIDevOut", 1) or "",
        "limit_midi": gain_limit(),
        "led_feedback": True,
        "toggle_hardware": False,
        "bindings": [b for item in midi.findall("MidiMapItem") if (b := binding(item))],
        "labels": [params.findtext(k, "").strip() or d for k, d in zip(label_keys, LABELS)],
        "inputs": [device("InputDev", i) for i in range(1, 6)] + [None] * 3,
        "outputs": [device("OutputDev", i) for i in range(1, 6)] + [None] * 3,
        "channels": [mix("Strip", i) for i in range(1, 9)],
        "buses": [mix("Bus", i) for i in range(1, 9)],
    }


def remote_dll():
    if sys.platform != "win32" or ct.sizeof(ct.c_void_p) != 8:
        raise RuntimeError("Python Windows 64 bits requis pour la lecture en direct.")
    tasklist = Path(os.environ["SystemRoot"]) / "System32/tasklist.exe"
    result = subprocess.check_output(
        [str(tasklist), "/FO", "CSV", "/NH", "/FI", "IMAGENAME eq voicemeeter8*"],
        creationflags=subprocess.CREATE_NO_WINDOW, timeout=5,
    ).lower()
    if not any(b'"' + name + b'"' in result for name in (b"voicemeeter8.exe", b"voicemeeter8x64.exe")):
        raise RuntimeError("Potato inactif.")
    for folder in ("ProgramFiles(x86)", "ProgramFiles"):
        if folder in os.environ:
            path = Path(os.environ[folder]) / "VB/Voicemeeter/VoicemeeterRemote64.dll"
            if path.is_file():
                return ct.WinDLL(str(path))
    raise RuntimeError("VoicemeeterRemote64.dll introuvable.")


def overlay_live(profile):
    """Les seules fonctions VBVMR utilisées sont les lecteurs et la gestion de session."""
    dll = remote_dll()
    dll.VBVMR_GetVoicemeeterType.argtypes = [ct.POINTER(ct.c_long)]
    dll.VBVMR_GetParameterFloat.argtypes = [ct.c_char_p, ct.POINTER(ct.c_float)]
    dll.VBVMR_GetParameterStringW.argtypes = [ct.c_char_p, ct.POINTER(ct.c_wchar)]
    failed, changes = [], []

    def read(key, old):
        buffer = ct.c_float()
        rc = dll.VBVMR_GetParameterFloat(key.encode("ascii"), ct.byref(buffer))
        if rc != 0 or not math.isfinite(buffer.value):
            failed.append(key)
            return old
        value = (buffer.value >= 0.5) if isinstance(old, bool) else round(buffer.value, 4)
        if old != value:
            changes.append(f"{key} {old} -> {value}")
        return value

    rc = dll.VBVMR_Login()
    if rc < 0:
        raise RuntimeError(f"Connexion Remote impossible ({rc}).")
    try:
        kind = ct.c_long()
        for _ in range(8):
            if (dll.VBVMR_IsParametersDirty() >= 0
                    and dll.VBVMR_GetVoicemeeterType(ct.byref(kind)) == 0 and kind.value == 3):
                break
            time.sleep(0.05)
        else:
            raise RuntimeError("Aucune instance Potato joignable.")
        for prefix, section, devices in (("Strip", "channels", "inputs"), ("Bus", "buses", "outputs")):
            for i, data in enumerate(profile[section]):
                base = f"{prefix}[{i}]."
                for field in ("gain", "mute", "mono", "solo"):
                    if field in data:
                        data[field] = read(base + field.capitalize(), data[field])
                if "routes" in data:
                    data["routes"] = [read(base + bus, val) for bus, val in zip(ROUTES, data["routes"])]
                if i < 5:
                    key = base + "Device.name"
                    text = ct.create_unicode_buffer(1024)
                    if dll.VBVMR_GetParameterStringW(key.encode("ascii"), text) == 0:
                        current = device_name(text.value)
                        if current != profile[devices][i]:
                            changes.append(key)
                            profile[devices][i] = current
                    else:
                        failed.append(key)
    finally:
        dll.VBVMR_Logout()
    if failed:
        print("Champs repris du XML : " + ", ".join(failed), file=sys.stderr)
    print(f"Remote Potato : {len(changes)} différences avec le XML.")
    for message in changes:
        print("  " + message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True, help="Nouveau fichier JSON du profil")
    parser.add_argument("--xml", type=Path, help="Fichier XML Potato à lire au lieu du plus récent")
    parser.add_argument("--xml-only", action="store_true", help="Ignorer les réglages en direct")
    parser.add_argument("--devices", type=Path, help="Inventaire local issu de la commande --verify de RustMeeter")
    parser.add_argument("--force", action="store_true", help="Remplacer le JSON de sortie s'il existe")
    args = parser.parse_args()
    if args.out.suffix.lower() != ".json":
        parser.error("Le fichier de destination doit être un .json.")
    if args.out.exists() and not args.force:
        parser.error("La destination existe déjà. Choisir un autre nom ou ajouter --force.")
    try:
        source = args.xml or latest_xml()
        profile = read_xml(source)
        print(f"Source : {source.name}, {len(profile['bindings'])} affectations MIDI.")
        if not args.xml_only:
            try:
                # Une déconnexion en cours de lecture ne doit pas produire un profil partiel.
                current = deepcopy(profile)
                overlay_live(current)
            except (OSError, RuntimeError, AttributeError, subprocess.SubprocessError) as exc:
                print(f"Lecture en direct indisponible : {exc} Réglages XML conservés.", file=sys.stderr)
            else:
                profile = current
        if args.devices:
            inventory = json.loads(args.devices.read_text(encoding="utf-8"))
            for key in ("inputs", "outputs"):
                for i, name in enumerate(profile[key]):
                    if name and len(name) >= 30 and name not in inventory[key]:
                        matches = [d for d in inventory[key] if d.startswith(name)]
                        if len(matches) == 1:
                            profile[key][i] = matches[0]
        # Le pilote RustMeeter crée ces périphériques au démarrage de l'application.
        # L'import doit aussi fonctionner quand le mixeur n'est pas lancé.
        for i, name in enumerate(("MASTER", "AUX", "EXTRA"), 5):
            profile["inputs"][i] = f"Écoute PC · RustMeeter {name}"
        profile["outputs"][5] = "RustMeeter Send B1"
        content = json.dumps(profile, ensure_ascii=False, indent=2, allow_nan=False)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        with args.out.open("w" if args.force else "x", encoding="utf-8") as file:
            file.write(content + "\n")
        print(f"Profil exporté : {args.out}")
    except (OSError, ValueError, KeyError, ET.ParseError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
