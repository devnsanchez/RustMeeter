# RustMeeter 1.0.0 candidate · Contrôles isolés

Un envoi enregistré vers B1 pouvait faire bouger son indicateur quand le mix fonctionnait sans cette sortie. Le calcul des crêtes prend désormais les flux ouverts, avec prise en compte des échantillons acceptés par les files secondaires. Le test `mixer_distributes_to_two_clocks_and_applies_latest_controls` vérifie le silence du bus absent et la distribution vers deux sorties fictives. Les réglages du profil restent inchangés.

La console signale les entrées qui reçoivent du son et les envois indisponibles. La page Voix utilise les affectations MIDI du profil. Les tests de session vérifient la conservation du dernier mix après l’échec d’une écriture. Les essais ne sollicitent aucun appareil.

## Mesures synthétiques

Comparaison sur Windows x64 des sources 0.2.22 `5a97111` et du code candidat en compilation optimisée. Six séries par variante, en alternant avant, après, après, avant. Chaque série comprend 100 blocs de chauffe et 1 000 blocs de 480 images stéréo à 48 kHz par scénario. Le tableau donne les médianes des six mesures de chaque indicateur.

| Scénario | Temps médian avant | Temps médian après | 95e centile avant | 95e centile après |
|---|---:|---:|---:|---:|
| Huit entrées alignées | 86,45 µs | 87,30 µs | 141,35 µs | 115,30 µs |
| Silence | 84,00 µs | 80,25 µs | 127,80 µs | 105,45 µs |
| Deux sources actives | 100,25 µs | 99,00 µs | 147,95 µs | 142,90 µs |
| Routage dense et effets | 258,65 µs | 264,90 µs | 371,20 µs | 340,95 µs |

```powershell
cargo test --release --locked -p rustmeeter audio_graph -- --ignored --nocapture
```

Les trajets stabilisés évitent désormais des additions de silence. La médiane progresse légèrement avec deux sources et au repos, mais le scénario dense prend environ 2,4 % de plus. Aucun des 48 000 blocs chronométrés ne dépasse 10 ms sur ce poste partagé. Ces valeurs mesurent le calcul synthétique. La latence physique, les pertes en usage prolongé, la reconnexion USB du Korg, la restitution B1, la mise à niveau et la diffusion restent à valider.
