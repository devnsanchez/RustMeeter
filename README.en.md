# <img src="https://raw.githubusercontent.com/devnsanchez/RustMeeter/main/assets/RustMeeter.png" width="40" height="40" alt="" align="absmiddle"> RustMeeter

[Français](README.md) · [Official site](https://devnsanchez.github.io/RustApps/en/#RustMeeter) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Report a bug](https://github.com/devnsanchez/RustMeeter/issues/new?template=bug.md) · [Contribute](CONTRIBUTING.md)

RustMeeter is a Windows x64 audio mixer. Adjust the game and voice chat separately, keep music in your headphones and choose what goes to a call.

> **Windows x64** · [Release notes and installers](https://github.com/devnsanchez/RustMeeter/releases/latest)
>
> The installer described in the French guide is unsigned. Check the release notes and SHA-256 checksum before running it. A matching checksum alone does not establish publisher identity. If Windows warns you, stop and keep protection enabled.

![Eight mixer channels above eight outputs. The USB microphone is muted and several tracks show activity.](docs/console.png)

## Follow the signal

In 1.2.0 choose **Console → Raccourcis MIDI**. Hover over a mixer control and press a MIDI button or move a fader or knob. You can also switch to **Routage** or **Voix** while editing. Right-click a control to clear its binding. Conflicts require confirmation. Choose **Appliquer** to activate your changes or **Annuler** to discard them. The mixer keeps running while you assign MIDI CCs.

In 1.1.0 the number above a fader shows its gain in dB. Tall strips also show 2.4 seconds of input levels, even while muted. RustMeeter only holds these readings in memory. It does not record audio.

1. In the sample mix, **Jeux** (Games) goes to headphones on A1 and speakers on A2. Lowering its fader leaves the call level unchanged.
2. **Musique** (Music) goes to A1 and A3. Each send determines which output receives the track.
3. Check every send to B1 before a call. A track in your headphones can also reach the virtual microphone if its B1 send is enabled.

## Requirements and limits

Physical inputs work without an extra driver. Splitting applications or creating a virtual microphone requires Synchronous Audio Router. A Korg nanoKONTROL2 is optional. Actual audio routing and MIDI reconnect behaviour need testing on each setup.

With version 1.0.1, if opening the nanoKONTROL2 input times out in Windows, RustMeeter retries in a separate MIDI process. The mixer keeps its current levels, routing and microphone state. Disconnecting MIDI closes the helper.

## Give feedback without installing

On the [sample console](docs/console.png), how would you check whether music reaches the virtual microphone? [Share your answer in RustApps Discussions](https://github.com/devnsanchez/RustApps/discussions) and mention **RustMeeter**. English and French are both welcome.

Check the version in the release notes before testing an upgrade. For a code change, see the [build instructions in French](README.md#compilation) and the [contribution guide](CONTRIBUTING.md).

[Privacy](PRIVACY.md) · [Report a security issue privately](SECURITY.md) · [License](LICENSE)
