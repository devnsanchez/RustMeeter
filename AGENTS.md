# Travailler sur RustMeeter

Ce guide couvre tout le dépôt. Le [README](README.md) décrit les commandes de la console, le profil fourni et les essais sur matériel.

## Vérifier un changement

Depuis la racine, sous Windows x64 avec Rust stable MSVC, les outils C++ et le SDK Windows, exécuter dans PowerShell les commandes suivantes. Elles ne démarrent ni le mix ni l’hôte audio.

```powershell
cargo fmt --all -- --check
cargo test --release --locked --workspace
cargo clippy --release --locked --workspace --all-targets -- -D warnings
cargo build --release --locked --workspace
```

Ajouter un test de régression près du code modifié. Pour cibler le traitement vocal, utiliser `cargo test --release --locked -p rustmeeter dsp::voice`. Pour isoler l’hôte, utiliser `cargo test --release --locked -p ondes-pilote`. Distinguer dans le bilan les tests automatisés, les essais sur matériel et les vérifications omises.

## Où intervenir

| Sujet | Fichiers et comportement à préserver |
|---|---|
| Démarrage | `src/main.rs`, `src/ui.rs`, `src/ui/login.rs`. Une session enregistrée valide reprend automatiquement si `auto_mix` est actif. Sans session, le mix reste en veille. Avant toute reprise automatique et en mode `--autostart`, couper la première entrée et désactiver les effets vocaux avant la connexion MIDI et l’ouverture des flux. Seul `--autostart` peut restaurer les périphériques Windows par défaut ou masquer la fenêtre au lancement. Une reconnexion USB ne doit pas réinitialiser le mix. |
| Profils et MIDI | `src/profile.rs`, `src/midi.rs`, `src/midi/`. Migrer les anciens profils en mémoire. Conserver les affectations personnalisées, les commandes déjà attribuées et les choix explicites de périphérique. |
| Console et notifications | `src/ui/`, `src/overlay/`. Déplacer une piste dans la grille doit conserver son indice, ses envois et ses commandes MIDI. |
| Son | `src/audio.rs`, `src/dsp.rs`, `src/dsp/voice.rs`. La première sortie sélectionnée cadence le mix. Éviter les allocations, les opérations bloquantes et les accès disque dans les callbacks audio. Conserver les contrôles anti-boucle avant ouverture des flux. |
| Périphériques virtuels | `src/endpoints.rs`, `pilote/src/lib.rs`, `pilote/src/pcm.rs`, `pilote/src/b1.rs`. Garder les noms, identifiants et indices Ondes stables. En production, Send B1 sert d’horloge. Micro B1 reçoit uniquement la file privée du mixeur ou du silence. |
| Windows | `src/app_audio/` gère les préférences par application. `src/windows_audio.rs` gère les périphériques par défaut. Préserver les choix concurrents de l’utilisateur lors d’une restauration. |

## Protéger la session en cours

- Pour inspecter les ports et simuler les commandes MIDI sans ouvrir de flux, utiliser exactement `--verify <profil.json> <rapport.json>` avec deux chemins distincts et un rapport inédit. La version 1.2.2 refuse un rapport existant. Les versions antérieures peuvent ouvrir la console si le nombre d’arguments est incorrect. Le rapport contient des noms locaux.
- Réserver `--autostart`, `ondes-pilote.exe` et l’exemple `boucle_virtuelle` aux essais planifiés. Les deux derniers peuvent relier directement Send B1 à Micro B1. Ne pas les inclure dans l’archive utilisateur.
- Les fichiers de session sont lus à côté de l’exécutable. Pour un essai manuel, utiliser un dossier séparé. Exclure de Git et des releases `Session.json`, `Disposition.json`, `IconesApplications.json`, `RoutagesEnAttente.json` et les rapports locaux.
- Garder aussi `RepliWindows.json` privé. Ce fichier facultatif contient six identifiants dans l’ordre console, multimédia et communications, d’abord en lecture puis en capture. Sans lui, un ancien périphérique physique ne déclenche aucune correction automatique.

## Préparer une version

Le [script de paquet](tools/package.ps1) utilise la version de `Cargo.toml`, le profil portable à la racine et la partie du README précédant `## Compilation`. Conserver cette séparation lors des modifications du guide. Vérifier les licences, tester l’archive extraite et comparer son SHA-256 à celui de la release. Le script ne pousse ni commit ni tag.
