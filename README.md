# <img src="https://raw.githubusercontent.com/devnsanchez/RustMeeter/main/assets/RustMeeter.png" width="40" height="40" alt="" align="absmiddle"> RustMeeter

<!-- rustapps-community -->
[English](README.en.md) · [Site officiel](https://devnsanchez.github.io/RustApps/#RustMeeter) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Signaler un bug](https://github.com/devnsanchez/RustMeeter/issues/new?template=bug.md) · [Contribuer](CONTRIBUTING.md)
<!-- /rustapps-community -->

RustMeeter est une **console de mixage pour Windows x64**. Baissez le son du jeu sans toucher au volume de l’appel, gardez la musique dans le casque et choisissez les pistes que vos correspondants entendront.

[**Télécharger la version Windows**](https://github.com/devnsanchez/RustMeeter/releases/latest) · [Installation](#installation) · [Premier mix](#premier-mix) · [Routage](#routage) · [MIDI et voix](#midi-et-voix) · [Dépannage](#dépannage) · [Compilation](#compilation) · [Guide des agents](AGENTS.md)

![Huit pistes au-dessus des huit sorties de RustMeeter. Le micro USB est coupé et les niveaux du jeu, de la musique et de l’appel sont visibles.](docs/console.png)

*Console de démonstration de la version 1.1.0. La piste **Jeux** va au casque (A1) et aux enceintes (A2). **Musique** va au casque et au salon (A3). Le curseur de chaque colonne règle cette piste seule.*

Pour séparer les applications ou créer un micro virtuel, il faut le pilote **Synchronous Audio Router**. Vous pouvez mixer des entrées physiques sans ce pilote. Le contrôleur MIDI Korg nanoKONTROL2 est facultatif.

> **[Dernière version stable pour Windows x64](https://github.com/devnsanchez/RustMeeter/releases/latest)** · Installateur non signé. Mettez RustApps à jour avant de choisir **Installer** ou **Mettre à jour**. Pour une installation manuelle, vérifiez le SHA-256 indiqué sur la page de téléchargement. En cas d’alerte, arrêtez l’installation et gardez les protections Windows actives.
>
> Les [essais d’installation sur Windows Server 2025 x64](https://github.com/devnsanchez/RustMeeter/actions/workflows/qualifier-v1.yml) utilisent des données fictives. Le fonctionnement des voyants et des sorties audio dépend du matériel. [Sécurité](SECURITY.md) · [Données personnelles](PRIVACY.md)

La version de RustMeeter apparaît au bas de chaque page, à gauche du bouton **Actualiser**. Quand la console est masquée, survolez son icône dans la zone de notification Windows pour lire la version en cours.

### Raccourcis MIDI dans la version 1.2.0

Dans **Console → Raccourcis MIDI**, survolez la commande à régler et utilisez le bouton, le curseur ou le potentiomètre de votre contrôleur. Le mix continue pendant la configuration. Les changements prennent effet ensemble avec **Appliquer**.

### Console de studio dans la version 1.1.0

Le nombre au-dessus du curseur indique le gain réglé en dB. La barre à droite suit le niveau du signal. Quand la piste est assez haute, le tracé sous son nom montre les 2,4 dernières secondes du niveau d’entrée. Il reste visible sur une piste coupée pour aider à repérer une source active. Il ne prouve pas qu’un son est envoyé. RustMeeter ne conserve que des valeurs de niveau en mémoire, sans enregistrer le son.

La teinte rouge indique une coupure. Le contour ambre signale un envoi enregistré mais indisponible pendant le mix. Les couleurs de piste et le contraste restent personnalisables dans **Paramètres → Apparence**.

### Reconnexion du Korg dans la version 1.0.1

Si le nanoKONTROL2 reste en attente au démarrage malgré sa présence dans Windows, RustMeeter tente de rouvrir le port dans un processus séparé. Le mix continue, avec les mêmes volumes et le même état du micro. Le processus MIDI se ferme avec la connexion.

### Nouveautés de la version 1.0.0

Sur la console, les trois traits près du nom de la piste indiquent un signal en entrée, même si le son est coupé. Pendant le mix, un contour ambre désigne un envoi enregistré mais indisponible. Survolez la destination pour en connaître la raison. Une sortie absente reste à zéro. Le niveau d’un bus ne confirme pas le volume entendu à distance.

La page **Voix** distingue la veille, une sortie fermée et un envoi autorisé. Les indications MIDI suivent les commandes réellement associées au profil. RustMeeter vérifie le mix et écrit la nouvelle session sur disque avant de remplacer la précédente. Les limites de taille sont de 4 Mio par fichier de session et 32 Mio pour la bibliothèque de profils.

## Installation

1. **Choisissez le mode de fonctionnement** dans le tableau ci-dessous. Pour séparer les applications ou utiliser le micro virtuel, installez [Synchronous Audio Router 0.14.0 pour Windows x64](https://github.com/eiz/SynchronousAudioRouter/releases/tag/v0.14.0) avec le fichier `SynchronousAudioRouter-0.14.0.433-x64.msi` de l’éditeur.
2. **Installez RustMeeter**. Si la console est ouverte, attendez la fin du mix et choisissez **Quitter RustMeeter** dans la zone de notification. Ouvrez ensuite `RustMeeter-1.2.2-windows-x64-setup.exe`. Une nouvelle installation utilise `%LOCALAPPDATA%\Programs\RustMeeter`. Une mise à jour conserve le dossier de l’installation existante pour retrouver les profils, les réglages, la session et le démarrage Windows. Ouvrez **RustMeeter** depuis le menu Démarrer. Le pilote SAR est facultatif et s’installe séparément. RustApps fournit RustPilot pour les mises à jour groupées.
3. Baissez le volume d’écoute et libérez les périphériques que d’autres logiciels utilisent en exclusivité. Sans session enregistrée, le mix reste **En veille**. Dès qu’une session valide existe, RustMeeter démarre le mix à chaque lancement, y compris depuis le menu Démarrer. La première entrée est coupée et les effets vocaux sont désactivés à la reprise.

| Mode | Matériel et logiciel | Possibilités |
|---|---|---|
| Mix complet | Pilote SAR x64, au moins une sortie d’écoute pour entendre le mix | Six groupes d’applications, sources physiques, micro virtuel et effets |
| Mix physique seul | Une entrée et une sortie physiques, pilote absent ou incomplet | Mix des sources physiques. Les affectations RustMeeter restent enregistrées et inactives. |
| Commandes MIDI | Korg nanoKONTROL2 facultatif | Volumes, coupures, envois et effets. La souris suffit pour utiliser la console. |

### Premier mix et confidentialité

Dans **Pilote → Premier mix et retour**, vérifiez les périphériques détectés et les trajets audio avant de démarrer. Sur une installation neuve sans session ni préférences, cette aide s’ouvre au premier lancement manuel. Si le pilote manque, le guide fournit le lien vers la version x64 de l’éditeur. Il ne lance aucune installation.

Les **entrées ouvertes** sont les sources que le moteur a ouvertes pour le mix. Les **envois autorisés vers Micro B1** tiennent compte de la sortie Send B1, des routes, du mode Solo, des coupures et des niveaux. Cette indication ne mesure pas ce que reçoit votre correspondant. Vérifiez le microphone choisi dans le logiciel d’appel. Avant le démarrage, l’aperçu indique ce que les réglages actuels permettront.

Avant de modifier vos choix Windows, utilisez **Sauvegarder les choix actuels** dans le guide. La sauvegarde refuse de remplacer un fichier existant et demande que les six rôles utilisent des périphériques extérieurs à RustMeeter. Pour revenir à ces choix, arrêtez le mix puis choisissez **Préparer la restauration**. Vérifiez les rôles affichés et confirmez. Les rôles déjà repris par un autre périphérique sont conservés. Une modification des choix pendant la préparation annule la demande. Les affectations par application et la grille restent indépendantes.

RustMeeter fonctionne sans Voicemeeter et sans station audio. Les huit périphériques virtuels utilisent le préfixe **RustMeeter**. Leurs identifiants restent inchangés. Les anciens noms sont reconnus dans les profils et les routages existants. L’installateur ne contient aucun pilote et ne crée aucun raccourci de démarrage.

<details>
<summary>Vérifier l’installateur avec PowerShell</summary>

Enregistrez l’installateur et le fichier `SHA256SUMS.txt` de la même version dans un dossier, puis ouvrez PowerShell dans ce dossier.

```powershell
$checked = 0
foreach ($line in Get-Content .\SHA256SUMS.txt) {
    $expected, $file = $line -split '\s+', 2
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { continue }
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $expected) {
        throw "Empreinte SHA-256 différente. Ne pas utiliser $file."
    }
    $checked++
    "Fichier vérifié — $file"
}
if (!$checked) { throw 'Aucun fichier de la version trouvé.' }
```

</details>

## Premier mix

Pour une première écoute, commencez avec une seule application. Vous pourrez ensuite décider si tout le son de Windows doit passer par RustMeeter.

1. **Choisissez la sortie.** Dans **Console**, cliquez sur le titre **A1** puis sur **Périphérique Windows**. Sélectionnez votre casque ou vos enceintes, puis **Terminé**. Utilisez A2 pour une seconde destination si nécessaire. Pour changer de périphérique plus tard, arrêtez le mix.
2. **Choisissez une source.** Avec **Pilote 8/8**, ouvrez **Applications** et cochez **MASTER** sur la ligne du navigateur. Sans pilote, choisissez une entrée physique sur **Ligne** puis activez son bouton **A1**.
3. **Vérifiez le trajet.** Dans **Routage**, l’envoi de la piste vers A1 doit être actif. Vérifiez aussi **Mute** sur la piste et le bus. Cliquez sur **Démarrer le mix** puis **Démarrer** ou **Démarrer le mix physique seul**.
4. **Lancez une lecture.** Les indicateurs de la piste et de la sortie A1 doivent réagir. Remontez progressivement le volume. Le mix s’enregistre automatiquement.
5. Pour traiter l’ensemble des sons du PC, choisissez ensuite **RustMeeter MASTER** comme sortie par défaut dans Windows. Notez votre ancien choix pour pouvoir le restaurer.

> **Microphone** — Une entrée sélectionnée est ouverte pendant le mix, même si sa piste est coupée. Laissez **Aucun** si vous ne voulez pas ouvrir le micro. Pour entendre votre voix, utilisez un casque afin d’éviter le larsen.

## Routage

Dans **Applications**, les filtres **Toutes**, **En lecture** et **En attente** indiquent combien d’applications correspondent à la recherche. Choisissez **En attente** pour retrouver les sorties demandées avant le premier son ou encore indisponibles. Le filtre ne change ni le mix ni les choix de sortie.

Une **piste** reçoit le son d’une source. Un **bus** regroupe les pistes qui lui sont envoyées. Chaque bouton d’envoi agit indépendamment. Activer A2 ne désactive pas A1.

| Source ou destination | Fonction dans le profil fourni | Réglage initial |
|---|---|---|
| Micro | Première entrée physique, effets de voix | −0,5 dB, **Mute**, vers B1 uniquement |
| Ligne | Seconde entrée physique | −22,2 dB, aucun envoi |
| RustMeeter MASTER | Son principal | −27,4 dB vers A1 |
| RustMeeter AUX | Deuxième groupe d’applications | −40,2 dB vers A1 |
| RustMeeter EXTRA | Appels, par exemple | −27,9 dB, activer A1 ou A2 pour écouter |
| RustMeeter MIX 1, MIX 2 et MIX 3 | Trois groupes indépendants | −24 dB chacun vers A1 |
| RustMeeter Send B1 | Horloge interne de la sortie B1 | Réservée au bus B1 |
| RustMeeter Micro B1 | Micro virtuel à sélectionner dans une application | Reçoit le mix envoyé à B1 |

Les huit bus s’appellent A1 à A5 et B1 à B3. Seul B1 possède un microphone virtuel dans cette version. **Ne choisissez jamais RustMeeter Send B1 comme sortie générale ou sortie d’une application.** Le signal destiné au micro passe par une file privée. Les sons qu’un autre client envoie sur Send ne doivent pas y entrer.

### Exemple pour un jeu et un appel vocal

Supposons que les enceintes soient sur A1 et le casque sur A2.

| Son | Choix dans Windows ou dans le logiciel | Envois à activer dans RustMeeter |
|---|---|---|
| Jeu | Sortie **RustMeeter AUX** | AUX → A1, ou AUX → A2 pour jouer au casque |
| Interlocuteurs | Sortie **RustMeeter EXTRA** | EXTRA → A2 uniquement |
| Votre voix | Entrée **RustMeeter Micro B1** dans le logiciel d’appel | Choisir le vrai micro sur **Micro**, garder B1 actif et retirer **Mute** |

Pour éviter que les interlocuteurs s’entendent en retour, laissez **B1 désactivé sur EXTRA**. Le niveau d’entrée se mesure avant la coupure de la piste. Regardez le niveau du **bus B1** pour vérifier ce que vous transmettez. Couper la première piste laisse passer les autres sources éventuellement envoyées à B1.

### Affecter une application

Dans **Applications**, effectuez une recherche ou cliquez sur **Actualiser**, puis choisissez l’une des six colonnes. Vous pouvez aussi cliquer sur le titre d’une piste virtuelle dans **Console**, puis sur **Affecter des applications**.

- **Au premier son** indique que la demande attend le premier flux audio. Le début de la lecture peut encore passer par la sortie précédente.
- **Dernier choix** rappelle l’affectation connue. **Sortie utilisée** indique le périphérique détecté, éventuellement celui de la dernière lecture.
- **Par défaut** retire la préférence de l’application. Les choix se font indépendamment du bouton **Enregistrer** et peuvent persister dans Windows.

Les processus d’un même exécutable sont regroupés. Plusieurs onglets ou fenêtres peuvent donc partager une sortie. Les commandes de certains processus protégés restent désactivées. Une application qui impose son propre périphérique peut ignorer le choix Windows.

### Personnaliser la console

Cliquez sur le nom d’une entrée pour changer son libellé, sa source, sa balance, le mode mono, la porte de bruit (*gate*) ou la compression. Le nom Windows d’une piste virtuelle reste fixe. Un double-clic sur un curseur remet le gain à 0 dB.

Dans **Console → Disposition**, choisissez 4 à 8 colonnes et jusqu’à 4 rangées. Glissez les pistes ou sélectionnez successivement le départ et la destination. Deux cases occupées échangent leur place. **Appliquer** enregistre la grille. **Grille d’origine** restaure les deux rangées initiales. L’ordre visuel change aussi dans **Routage** et les commandes MIDI restent associées aux mêmes pistes.

## Paramètres

Ouvrez **Paramètres** dans la barre du haut. RustMeeter enregistre automatiquement vos préférences dans `Preferences.json`, à côté du programme. Le bouton **Enregistrer** de la barre du haut reste réservé au mix.

| Rubrique | Personnalisation |
|---|---|
| **Apparence** | Le thème Studio associe les surfaces graphite et les commandes bleu clair de la suite. Minuit et Graphite restent disponibles. Choisissez un duo de couleurs pour les pistes et renforcez le contraste des textes et des séparations. |
| **Console** | Ouvrez la grille, affichez les applications sur les pistes, les conseils ou les graduations. Avec **Glissement relatif**, un simple clic laisse le volume intact. Faites glisser le fader depuis sa position actuelle. Le double-clic le remet à 0 dB. |
| **Niveaux** | Choisissez le style des vumètres, leur vitesse de retour au silence et la précision d’affichage des gains. **Simuler un pic** anime le vumètre sans produire de son. |
| **Notifications** | Cliquez sur une des six positions sur l’écran miniature. Réglez la durée, le fondu et les icônes, puis utilisez **Tester l’affichage**. Le bouton **Régler dans MIDI** ouvre les options d’activation propres au profil. |
| **Fenêtre** | Choisissez l’onglet initial et l’ouverture en fenêtre agrandie pour le prochain lancement. Activez le maintien au premier plan ou la confirmation avant de quitter. |
| **Démarrage** | Réglez le lancement avec Windows, l’ouverture dans la zone de notification, la reprise automatique du mix, la connexion MIDI et le comportement de la croix. **Quitter RustMeeter** arrête complètement l’application. |
| **Mises à jour** | Activez ou désactivez **Vérifier automatiquement** et utilisez **Mettre à jour** pour consulter la dernière version stable sur GitHub. |

**Annuler la modification** revient au dernier réglage enregistré dans `Preferences.json`. **Réinitialiser…** rétablit les préférences d’origine après confirmation. Ces deux actions préservent le démarrage avec Windows, le mix, les commandes MIDI et la disposition de la grille.

Par défaut, la **croix** masque la fenêtre dans la zone de notification de Windows. Le mix et le contrôleur restent actifs. Cliquez sur l’icône près de l’horloge ou relancez RustMeeter pour retrouver la même console. Si l’icône manque, RustMeeter essaie de la recréer. Si Windows ne répond pas, la croix réduit la console dans la barre des tâches et le mix continue. Pour arrêter l’application, choisissez **Quitter RustMeeter** dans le menu de l’icône ou dans **Paramètres → Démarrage**. Si vous désactivez **Fermer dans la zone de notification**, la croix quitte l’application.

En cas d’erreur d’écriture, vérifiez que le dossier autorise les modifications puis cliquez sur **Réessayer l’enregistrement**. Si le fichier est illisible, RustMeeter utilise ses valeurs par défaut et attend votre choix avant de remplacer le fichier.

## Mises à jour

Depuis la 0.2.13, RustMeeter vérifie par défaut la dernière version stable sur [GitHub](https://github.com/devnsanchez/RustMeeter/releases/latest) en arrière-plan à chaque lancement. Depuis la 0.2.18, la vérification se répète toutes les six heures pendant la session. Une offre reportée ne déclenche pas de nouvelle alerte pour la même version durant cette session. Si le réseau est indisponible au démarrage, il réessaie une fois après 30 secondes. Si vous utilisez la 0.2.12 ou une version antérieure, installez d’abord la 0.2.13 ou une version plus récente avec le programme d’installation Windows.

Lorsqu’une nouvelle version est disponible, la console affiche les nouveautés. Si la fenêtre est masquée, une notification Windows vous invite à ouvrir la console. Vous pouvez choisir **Plus tard** puis retrouver l’offre en cliquant sur le numéro de version en bas de la fenêtre ou dans **Paramètres → Mises à jour**.

Avec la version installée, choisissez **Installer et relancer** quand vous pouvez interrompre le son brièvement. RustMeeter télécharge l’installateur, vérifie sa taille et son empreinte SHA-256 publiée par GitHub et enregistre le mix avant de quitter. Une copie des fichiers JSON, dont les profils, les préférences et la disposition, est conservée dans `%LOCALAPPDATA%\RustMeeter\Sauvegardes` avant l’installation. RustMeeter redémarre avec vos réglages de mix et de connexion MIDI.

## MIDI et voix

### Associer les commandes par survol

1. Dans **Console**, cliquez sur **Raccourcis MIDI**, à côté de **Disposition**. Attendez l’indication **MIDI connecté**. Pendant la configuration, les gestes MIDI laissent le mix tel quel.
2. Survolez par exemple **Solo** sur la piste Jeux. Appuyez sur le bouton MIDI voulu. Le bas de la console indique le canal et le numéro CC. Un point bleu repère chaque commande associée.
3. Continuez sur les autres commandes. Utilisez un curseur ou un potentiomètre pour les volumes et les six effets de voix. Utilisez un bouton pour les coupures, les solos, les sorties mono, les envois et **Play** ou **Stop**. Les onglets **Routage** et **Voix** restent accessibles dans ce mode.
4. Si une commande ou une touche est déjà prise, vérifiez l’affectation proposée. **Remplacer** déplace le raccourci. **Échanger** permute deux boutons ou deux réglages continus. Pour retirer une liaison, survolez la commande puis faites un clic droit ou appuyez sur **Suppr**.
5. **Appliquer** active les changements et la session les enregistre automatiquement. **Annuler** ou **Échap** abandonne les changements. Dans une demande de confirmation, **Échap** annule uniquement la proposition.

L’apprentissage accepte les messages MIDI Control Change (CC) des 16 canaux. Le même numéro CC sur deux canaux différents représente deux commandes distinctes. Les notes MIDI ne sont pas prises en charge. La grille peut être réorganisée sans déplacer les raccourcis d’une piste à une autre.

### Profil fourni et connexion

Par défaut, RustMeeter se connecte au contrôleur enregistré dès le lancement, indépendamment du démarrage du mix. Si vous désactivez **Connexion MIDI automatique** dans **Paramètres → Démarrage**, utilisez **MIDI → Connecter le MIDI** au prochain lancement.

Déplacez un curseur pour voir le numéro reçu, même si l’audio reste en veille. Le profil Patou utilise le canal 1 et limite le gain MIDI à 0 dB par défaut. Les numéros CC sont en décimal. Un tiret indique une commande libre.

| Curseur | Piste | Gain | Mute | Envoi A1 | Envoi A2 | Envoi B1 |
|---:|---|---:|---:|---:|---:|---:|
| 1 | Micro | 0 | 48 | — | 64 | — |
| 2 | MASTER | 1 | 49 | 33 | 65 | — |
| 3 | AUX | 2 | 50 | 34 | 66 | 32 |
| 4 | EXTRA | 3 | 51 | 35 | 67 | — |
| 5 | MIX 1 | 4 | 52 | 36 | 68 | — |
| 6 | MIX 2 | 5 | 53 | 37 | 69 | — |
| 7 | MIX 3 | 6 | 54 | 38 | 70 | — |
| 8 | Ligne | 7 | 55 | 39 | 71 | — |

**Effets de voix.** Dans **Voix**, glissez un cadran verticalement ou utilisez les potentiomètres du Korg. Essayez Ogre à 55 % et Écho à 25 %. **Play** (CC41) applique le mélange à la première piste. **Stop** (CC42) rend la voix naturelle et conserve les intensités. Ces boutons laissent le micro, les volumes et les envois dans leur état actuel.

| Potentiomètre | CC | Action |
|---|---:|---|
| 1 et 2 | 16 et 17 | Volumes des sorties A1 et A2 |
| 3 | 18 | Ogre, jusqu’à une octave plus grave |
| 4 | 19 | Hélium, jusqu’à une octave plus aiguë |
| 5 | 20 | Robot, voix métallique |
| 6 | 21 | Talkie-walkie, radio saturée |
| 7 | 22 | Alien, modulation de la voix |
| 8 | 23 | Écho, répétitions espacées de 225 ms |

Le dernier réglage non nul entre Ogre et Hélium prend la priorité. Les autres effets se cumulent. Double-cliquez sur un cadran pour remettre son intensité à zéro. **Tout à zéro** efface toutes les intensités et repasse sur Stop. Les effets démarrent toujours désactivés.

**Voyants et reconnexion.** Les 42 commandes comprennent 26 retours lumineux. **LED 26/26** confirme l’envoi des messages au port de sortie. L’affichage physique dépend du mode LED du contrôleur. Après une coupure USB, la reconnexion rétablit les voyants et conserve le mix. **Relancer le MIDI** force une nouvelle tentative. **Déconnecter** arrête les tentatives automatiques pour la session en cours.

Si un port du nanoKONTROL2 manque dans la liste MIDI classique de Windows, RustMeeter le recherche aussi via WinRT. L’entrée des commandes et la sortie des voyants se reconnectent séparément. Si plusieurs ports correspondent au même nom, RustMeeter attend un choix précis.

En cas de délai dépassé à l’ouverture de l’entrée WinRT (`0x800705B4`), la connexion de secours recherche de nouveau le nanoKONTROL2 dans Windows. Elle respecte les choix de port numéroté. Dans RustPilot, `midi.get` indique `isolated: true` lorsque ce relais est actif. Une seule console gère le son.

**Affichage à l’écran.** Dans **MIDI**, activez séparément **Barre de volume à l’écran** et **Notifier les envois**. Les notifications indiquent le niveau, la coupure, les effets ou la destination, même quand la console est réduite. Les icônes de volume, de coupure et d’envoi suivent les applications ouvertes sur la piste, même sans lecture. Si une application se ferme ou change de piste, son icône se met à jour pendant l’affichage. **Aperçu** montre la barre sans modifier le son.

## Sauvegarde et démarrage

### Conserver plusieurs profils

1. Réglez le mix puis ouvrez **Profils** en haut de la console, ou utilisez **Ctrl+Maj+S**.
2. Saisissez un nom, par exemple *Jeu* ou *Appel*, puis choisissez **Créer le profil**. Le son et le MIDI restent actifs. Les modifications suivantes sont enregistrées dans la session et la copie reste intacte.
3. Pour retrouver ces réglages, choisissez **Charger** puis confirmez. Le mix et le MIDI s’arrêtent. Vérifiez la première entrée et les sorties, puis relancez le mix et reconnectez le MIDI si nécessaire. Pour reprendre ces réglages au prochain lancement, cliquez sur **Enregistrer** ou utilisez **Ctrl+S**.

**Remplacer** met à jour le profil choisi avec le mix actuel. **Supprimer** retire uniquement la copie. Ces deux actions demandent confirmation. Le nom affiché sous **Profils** indique l’origine du mix actuel.

Un profil contient les pistes, les périphériques, les niveaux, les envois, les effets et les commandes MIDI. Les intensités vocales sont conservées et les effets restent désactivés au chargement. La disposition de la console, les préférences et les affectations Windows par application restent indépendantes.

### Session automatique

Le programme lit d’abord `Session.json` puis `Patou.json` à côté de l’exécutable. Les changements effectués dans la console, sur le contrôleur MIDI ou via RustPilot sont enregistrés après une courte pause, même quand la fenêtre est masquée. Si vous déplacez les curseurs en continu, une sauvegarde intermédiaire a lieu toutes les cinq secondes. À la fermeture normale, les derniers réglages sont enregistrés immédiatement. **Enregistrer** permet de le faire à tout moment. L’astérisque indique une modification en attente. En cas d’échec, un message s’affiche et une nouvelle tentative est effectuée automatiquement. Si le fichier est illisible, seule une sauvegarde explicite peut le remplacer.

Dans **Profils**, **Dernière session** recharge la session enregistrée et **Profil Patou** restaure le profil de référence en mémoire. Ces chargements demandent confirmation et arrêtent le mix et le MIDI. Le prochain changement du mix ou un clic sur **Enregistrer** mettra à jour la session.

| Fichier | Usage | À conserver lors d’une mise à jour |
|---|---|---|
| `Patou.json` | Profil de départ distribué. Les 22 commandes du fichier sont complétées en mémoire par 12 commandes MIX et 8 commandes de voix. | Garder le fichier fourni avec la nouvelle version. Sauvegarder séparément toute personnalisation. |
| `Session.json` | Périphériques, volumes, envois, effets et préférences MIDI | Oui |
| `Profils.json` | Copies personnelles du mix, conservées séparément de la session automatique | Oui |
| `Disposition.json` | Ordre et dimensions de la grille | Oui |
| `Preferences.json` | Apparence, console, niveaux, notifications, fenêtre, démarrage automatique du mix et du MIDI, ouverture et fermeture dans la zone de notification | Oui, pour retrouver vos préférences |
| `IconesApplications.json` | Cache des applications affectées, avec chemins locaux | Facultatif |
| `RoutagesEnAttente.json` | Affectations à appliquer au premier son | Seulement pour reprendre ces demandes sur le même PC |
| `RepliWindows.json` | Liste locale facultative des anciens périphériques reconnus au démarrage | Sur le même PC uniquement, absent de l’archive |
| `AudioAvantRustMeeter.json` | Six identifiants privés de périphériques par défaut sauvegardés sur demande | Sur le même PC uniquement, ne pas partager |

**Mise à jour.** Si vous changez de dossier, désactivez d’abord le démarrage avec Windows dans l’ancienne installation. Choisissez **Quitter RustMeeter**, conservez l’ancien dossier et extrayez la nouvelle version dans un autre dossier. Recopiez les fichiers choisis ci-dessus. Vérifiez le mix manuellement avant de réactiver le démarrage avec Windows. Les noms de périphériques peuvent varier selon le PC et le port USB.

**Démarrage facultatif avec Windows.** Testez et enregistrez une session fonctionnelle, puis activez **Paramètres → Démarrage → Démarrer avec Windows**. Cette option détecte, crée ou retire le raccourci `RustMeeter.lnk` du dossier Démarrage de votre compte. Il vise cette installation avec l’argument `--autostart`. Un raccourci vers un autre programme ou utilisant d’autres arguments est conservé.

**Démarrer dans la zone de notification** est activé par défaut. À l’ouverture de session, RustMeeter démarre sans afficher la fenêtre. Cliquez sur l’icône près de l’horloge ou ouvrez le programme manuellement pour afficher la console. Vous pouvez choisir séparément ce que fait la croix. Si Windows ne peut pas afficher l’icône après 15 secondes de tentatives, la console reste accessible depuis la barre des tâches. RustMeeter continue à réessayer en arrière-plan.

**Démarrer le mix automatiquement** est activé par défaut dans **Paramètres → Démarrage**. Désactivez cette option pour ouvrir RustMeeter en veille. **Arrêter le mix** le coupe jusqu’au prochain lancement. Rouvrir la fenêtre depuis la zone de notification conserve l’état du mix en cours.

- À la reprise, la première piste est coupée et les effets désactivés avant de connecter le MIDI et de lancer le mix. Les entrées sélectionnées sont ouvertes, même si elles sont coupées dans la console. Les autres envois B1 restent actifs.
- À l’ouverture de session Windows, RustMeeter vérifie deux fois que les périphériques sont disponibles avant d’ouvrir les flux. Pendant les deux premières minutes du démarrage automatique, il relance le mix si un flux se coupe, si le pilote s’arrête ou si l’horloge de Send B1 reste bloquée cinq secondes. Un arrêt volontaire annule ces tentatives. Le mix peut démarrer avant la connexion du contrôleur. Une session invalide suspend le démarrage automatique.
- Avec `--autostart`, le programme peut remplacer des périphériques par défaut Windows reconnus comme anciens (Voicemeeter VAIO, Send B1 ou identifiants explicitement configurés) par MASTER pour la lecture, EXTRA pour les communications et Micro B1 pour la capture. Il n’impose pas ces choix en continu.

Le bouton **Arrêter le mix** conserve les périphériques virtuels et rend le micro virtuel silencieux. **Quitter RustMeeter** retire les périphériques RustMeeter. Pour revenir au fonctionnement antérieur, rétablissez les préférences **Par défaut** dans **Applications**, puis utilisez **Pilote → Premier mix et retour** avant de quitter. Sans sauvegarde, sélectionnez vos anciens périphériques de lecture, d’enregistrement et de communication dans Windows.

## Dépannage

| Symptôme | Vérification |
|---|---|
| **Pilote incomplet** | Vérifiez l’installation de SAR x64, fermez les autres instances, puis utilisez **Actualiser**. En cas d’arrêt de l’hôte, relancez RustMeeter. |
| **Destination à choisir** ou silence | Affectez un périphérique physique à A1 ou A2. Suivez le signal de la piste au bus. Vérifiez les niveaux, **Mute**, **Solo** et les envois. EXTRA et Ligne démarrent sans envoi. |
| **Périphérique absent** ou occupé | Arrêtez le mix. Sélectionnez à nouveau le bon périphérique ou **Aucun** pour les pistes inutilisées. Fermez les logiciels qui réservent le matériel. |
| Une application reste sur l’ancienne sortie | Choisissez le périphérique par défaut dans ses propres réglages. Relancez la lecture ou l’application et vérifiez **Sortie utilisée**. |
| Micro B1 silencieux | Vérifiez le vrai micro, les autorisations Windows, la coupure sur Micro et B1 et l’envoi vers B1. Gardez **RustMeeter Send B1** sur le bus B1 et **RustMeeter Micro B1** dans le logiciel destinataire. Le pilote utilise 48 kHz stéréo. |
| Un bouton demande deux appuis | Si le Korg utilise le mode *Toggle*, déconnectez le MIDI, cochez **Boutons à verrouillage matériel** et reconnectez. Laissez cette case vide en mode *Momentary*. |
| Korg USB en erreur Windows (code 10) | Windows détecte le nanoKONTROL2 mais ne parvient pas à le démarrer. Si le message persiste, rebranchez uniquement le Korg, de préférence sur le PC si vous utilisez un concentrateur. Laissez le mix actif. RustMeeter rétablit les commandes et les voyants dès le retour des ports MIDI. |
| `VCRUNTIME140.dll` manque | Installez le [redistribuable Microsoft Visual C++ x64](https://aka.ms/vs/17/release/vc_redist.x64.exe) puis relancez RustMeeter. |

Les fonctions ASIO, VBAN, MacroButtons et les microphones virtuels B2 et B3 ne sont pas inclus dans cette version.

## Pilotage local par CLI et MCP

Avec le programme compagnon **RustPilot** installé séparément, la même session RustMeeter reçoit les commandes par un canal Windows local, y compris depuis la zone de notification. Une version déjà ouverte avant la mise à jour conserve son ancien fonctionnement jusqu’à sa prochaine ouverture. Pour vérifier le canal et lire les réglages sans démarrer le mix, utilisez ces commandes dans PowerShell.

```powershell
rustpilot status rustmeeter
rustpilot list rustmeeter
rustpilot rustmeeter state
rustpilot rustmeeter mix.get
rustpilot rustmeeter audio.plan
rustpilot rustmeeter midi.get
```

Si l’application est fermée, `rustpilot start rustmeeter` lance la console et peut ouvrir les flux de la session enregistrée. Vérifiez `running` et `audio_pending` dans `state`. La préférence `auto_mix` apparaît dans `prefs.get`. Si le mix reste en veille, vérifiez le plan et les niveaux avant d’utiliser `rustpilot rustmeeter audio.start confirm=true`. La commande `rustpilot rustmeeter audio.stop` arrête les flux et annule une tentative en attente.

Les entrées sont numérotées de 1 à 8. Les sorties suivent l’ordre A1 à A5, puis B1 à B3. Pour couper la première entrée ou lire l’aide d’une action, utilisez respectivement `rustpilot rustmeeter mix.set input=1 mute=true` et `rustpilot help rustmeeter mix.set`. La commande `mix.batch` valide tous les changements ensemble avant leur application. Le mix est enregistré automatiquement. `rustpilot rustmeeter profile.save` force une écriture immédiate dans `Session.json`. Vérifiez les champs `dirty` et `autosave_error` de `state` avant de quitter. Les préférences, la grille et les affectations par application sont enregistrées séparément.

Depuis la 0.2.22, `state` expose deux tableaux de huit booléens par ordre de piste. `opened_inputs` décrit les entrées ouvertes et `b1_routes_enabled` indique les trajets autorisés vers le micro virtuel. Ils restent à faux en veille.

Si le catalogue RustPilot comprend les profils personnels, `rustpilot rustmeeter profile.create name=Jeu` crée une copie du mix et `rustpilot rustmeeter profile.list` affiche les noms enregistrés. Les commandes `profile.replace name=Jeu` et `profile.delete name=Jeu` demandent `confirm=true`. La commande `profile.load profile=Jeu confirm=true` arrête le mix et le MIDI avant de charger le profil. Vérifiez la session avant de l’utiliser.

Dans un client MCP, configurez le serveur en mode standard avec la commande `rustpilot mcp`. Utilisez `rustpilot_catalog` avec `{"app":"rustmeeter"}`, puis `rustmeeter_read` ou `rustmeeter_write` selon l’action. Par exemple, `{"action":"mix.levels","args":{}}` lit les niveaux et `{"action":"mix.set","args":{"input":1,"mute":true}}` coupe la première entrée. Pour le routage, récupérez l’identifiant avec `apps.list`, envoyez `apps.route` puis vérifiez la destination réelle avec `apps.list`. Une demande en attente peut nécessiter la reprise de la lecture dans l’application concernée.

## Compilation

**Pour les agents et les contributeurs**, commencez par [AGENTS.md](AGENTS.md). Ce fichier précise les invariants audio, les tests ciblés et les essais qui demandent un poste dédié.

Le projet cible Windows x64, Rust stable MSVC (édition 2024), les outils de compilation Visual C++ et le SDK Windows. Cargo utilise les ressources déjà présentes dans `assets/`. Le pilote SAR, le contrôleur MIDI, Node.js et Python ne sont pas requis pour compiler ou exécuter les tests automatiques.

```powershell
git clone https://github.com/devnsanchez/RustMeeter.git
Set-Location RustMeeter
rustup toolchain install stable-x86_64-pc-windows-msvc --profile minimal --component rustfmt,clippy
$env:RUSTUP_TOOLCHAIN = 'stable-x86_64-pc-windows-msvc'

cargo fmt --all -- --check
cargo test --release --locked --workspace
cargo clippy --release --locked --workspace --all-targets -- -D warnings
cargo build --release --locked --workspace
```

Ces quatre vérifications sont aussi exécutées par [la CI Windows](.github/workflows/ci.yml) pour les changements sur `main` et les pull requests. `Cargo.lock` est versionné. Pour essayer la compilation dans un dossier **neuf**, copiez le profil à côté de l’exécutable.

```powershell
$demo = New-Item -ItemType Directory -Path "work\demo-$([guid]::NewGuid())" -Force
Copy-Item .\target\release\rustmeeter.exe, .\Patou.json -Destination $demo.FullName
```

L’exécutable `ondes-pilote.exe` est un outil de diagnostic distinct. L’application principale intègre déjà l’hôte. **Ne distribuez pas cet outil** dans le ZIP utilisateur, car il peut relier directement Send B1 à Micro B1.

### Où modifier le code

| Besoin | Point d’entrée | Test ciblé après `cargo test --release --locked -p rustmeeter` |
|---|---|---|
| Chargement du profil, migration des commandes | [src/profile.rs](src/profile.rs), [Patou.json](Patou.json) | `profile::tests` |
| Démarrage, raccourci Windows, choix par défaut | [src/main.rs](src/main.rs), [src/ui/login.rs](src/ui/login.rs), [src/windows_audio.rs](src/windows_audio.rs) | `ui::login` ou `windows_audio` |
| Flux WASAPI, envois, effets | [src/audio.rs](src/audio.rs), [src/dsp.rs](src/dsp.rs), [src/dsp/voice.rs](src/dsp/voice.rs) | `audio::tests` ou `dsp::` |
| Préférences par application et icônes | [src/app_audio.rs](src/app_audio.rs), [src/app_audio/](src/app_audio/) | `app_audio::` |
| Commandes MIDI, reconnexion, notifications | [src/midi.rs](src/midi.rs), [src/midi/](src/midi/), [src/overlay/](src/overlay/) | `midi::` ou `overlay::` |
| Interface et disposition | [src/ui.rs](src/ui.rs), [src/ui/](src/ui/) | `ui::grid` |
| Paramètres et personnalisation | [src/ui/settings.rs](src/ui/settings.rs), [src/ui/settings/](src/ui/settings/), [src/ui/controls.rs](src/ui/controls.rs) | `ui::settings` ou `ui::controls` |
| Identité des périphériques, PCM et file privée B1 | [src/endpoints.rs](src/endpoints.rs), [pilote/src/](pilote/src/) | `endpoints::` puis `cargo test --release --locked -p ondes-pilote` |

### Diagnostic sans démarrer le mix

Après compilation, exécutez la commande depuis la racine avec **deux chemins distincts** après `--verify`. Le premier désigne un profil existant et le second un nouveau fichier de rapport. RustMeeter 1.2.2 refuse les arguments incomplets et les rapports déjà présents sans ouvrir le mix. L’exemple attend la fin du processus Windows avant de lire le rapport.

```powershell
New-Item -ItemType Directory -Force -Path .\work | Out-Null
$rapport = "work\audit-$([guid]::NewGuid()).json"
$p = Start-Process -FilePath .\target\release\rustmeeter.exe -WindowStyle Hidden -Wait -PassThru -ArgumentList '--verify', 'Patou.json', $rapport
if ($p.ExitCode -eq 2) { throw 'Vérifiez les arguments et les chemins du diagnostic.' }
if ($p.ExitCode -ne 0) { throw (Get-Content $rapport -Raw -Encoding UTF8) }
$r = Get-Content $rapport -Raw -Encoding UTF8 | ConvertFrom-Json
$r | Select-Object all_endpoints_detected, physical_only, missing, configured_path, plan_error
$r.tested.Count
```

Pour le profil fourni, `tested` doit contenir **42 commandes simulées**. Le rapport inventorie les ports visibles sans publier de périphériques, démarrer de flux ou envoyer de MIDI. Le code de sortie 0 confirme le contrôle du profil. `all_endpoints_detected` peut rester faux si aucun hôte n’est ouvert. `configured_path` peut être faux avant la sélection d’A1. Ce contrôle ne valide ni le son audible ni les voyants physiques. Gardez le rapport local.

### Essais sur matériel

Sur un poste réservé à l’essai, fermez RustMeeter et les clients qui utilisent ses périphériques. La commande suivante exige SAR x64 et ouvre les huit flux virtuels. Elle utilise temporairement une boucle directe, puis mesure la séparation des canaux et des sources, l’atténuation, les coupures, le rejet des flux parasites sur Send B1 et les commandes MIDI simulées.

```powershell
cargo run --release --locked --example boucle_virtuelle -- --profil Patou.json
```

L’exemple remplace les affectations physiques en mémoire. Il ne valide ni le matériel analogique ni la latence réelle. Pour les autres tests marqués `#[ignore]`, lisez leur prérequis puis lancez seulement le test approprié.

### Préparer une release

Après les quatre contrôles, exécutez `./tools/package.ps1` dans PowerShell 7 à la racine d’une copie propre. Le [script](tools/package.ps1) recompile le binaire avec des chemins de compilation anonymisés et prépare le ZIP Windows x64 avec `SHA256SUMS.txt` dans `outputs/releases/v<version>/`. Il conserve tout dossier existant et ne publie rien sur GitHub.

Pour créer également l’installateur, exécutez `./tools/installer.ps1` après la création du ZIP. Il utilise NSIS 3.13 et ajoute l’empreinte de l’installateur à `SHA256SUMS.txt`. Extrayez le ZIP dans un dossier vide et vérifiez le profil avec `--verify`. Faites correspondre le tag Git `v<version>` à la version du paquet `rustmeeter` dans [Cargo.toml](Cargo.toml). Contrôlez les [notices des dépendances](LICENCES-TIERS.txt) à chaque mise à jour de la version ou du verrou Cargo.

### Outils facultatifs

- [tools/import_potato.py](tools/import_potato.py) importe les commandes MIDI depuis un XML Potato. `python -X utf8 -B tools/import_potato.py --xml-only --out work/nouveau-profil.json` écrit une copie hors ligne. Sans `--xml-only`, l’outil tente aussi de lire les niveaux de l’instance active. Vérifiez les périphériques importés avant tout essai.
- [tools/export-brand.cjs](tools/export-brand.cjs) régénère les ressources graphiques avec Node.js et `@resvg/resvg-js` à partir de [assets/symbole.svg](assets/symbole.svg) et du bandeau [assets/logo.svg](assets/logo.svg).
- [L’hôte Rust](pilote/src/lib.rs) utilise le [protocole SAR 0.14](https://github.com/eiz/SynchronousAudioRouter/blob/v0.14.0/driver/docs/behavior.md). La [licence SAR](LICENCE-SAR.txt) concerne ce composant tiers. Le pilote noyau reste distribué par son éditeur.

## Licence du code original

Le code original de devnsanchez dans ce projet est distribué sous [licence MIT](LICENSE). Conservez la mention de droit d’auteur et le texte de la licence dans les copies et les parties substantielles du logiciel.

Les bibliothèques, polices et pilotes conservent leurs propres conditions. Voir [les notices des composants tiers](LICENCES-TIERS.txt) et [la licence de SAR](LICENCE-SAR.txt). Les noms, marques, logos et éléments appartenant à des tiers ne sont pas couverts par cette autorisation.
