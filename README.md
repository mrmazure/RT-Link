# RT Link

**Français** · [English](#english)

RT Link permet de préparer, d'enregistrer et de présenter ses émissions loin du studio. Il se connecte à [RT One](https://github.com/mrmazure/rtone), l'automate radio gratuit et libre, par internet ou par le réseau local. Il fonctionne sous Windows, Mac et Linux.

[Télécharger](https://www.radiotools.be/rtone/down/) · [Mode d'emploi](https://www.radiotools.be/rtone/wiki/rtlink.html) · [Site](https://www.radiotools.be/rtone/)

> RT Link est en version bêta. Mettez toujours RT One et RT Link à jour ensemble.

![Édition d'une playlist dans RT Link](https://www.radiotools.be/rtone/img/rtlink-playlist.webp)

## Fonctions

- **Playlists et modèles** : création, modification et génération avec les règles de rotation de RT One. Une playlist ouverte est réservée : les autres postes la voient en lecture seule.
- **Chansons** : écoute, fiches, points de mix et envoi de fichiers vers le studio, avec détection des doublons.
- **Voice track** : enregistrement directement dans la playlist, entre deux titres.
- **Prise d'antenne** : micro en direct, retour de l'antenne au casque et contrôle de la playlist en cours. Les décomptes tiennent compte du délai de la connexion.
- **Agenda et flashs infos** : une rédaction peut mettre ses annonces à jour à distance.
- **Équipe** : un compte et des droits par personne, et un tchat avec le studio.
- **Plusieurs radios** : passage de l'une à l'autre depuis un menu.

L'interface existe en français, anglais, espagnol, italien et japonais.

## Installation

| Système | Version | Installation |
| --- | --- | --- |
| Windows | 10 ou 11, 64 bits | Lancez le fichier `.exe`, sans installation |
| Mac | macOS 11 ou plus récent, Apple Silicon ou Intel | Décompressez le `.zip` et glissez RT Link dans Applications |
| Linux | Ubuntu 22.04, Debian 12 ou plus récent, 64 bits | Ouvrez le paquet `.deb` |

## Se connecter à RT One

1. Dans RT One, ouvrez Configuration > Contrôle à distance. Générez le jeton, activez le serveur, puis créez un compte par personne.
2. Dans RT Link, ouvrez Configuration > Connexion. Entrez l'adresse, le port (9420 à l'origine), le nom et le mot de passe.

Depuis l'extérieur, le plus sûr est un réseau privé comme Tailscale ou WireGuard : aucun port n'est à ouvrir sur la box. Les autres possibilités sont dans le [mode d'emploi](https://www.radiotools.be/rtone/wiki/rtlink.html).

## Compiler

Il faut une version récente de [Rust](https://rustup.rs/) et un compilateur C :

- **Windows** : Visual Studio Build Tools, avec les outils C++
- **Mac** : `xcode-select --install`
- **Debian, Ubuntu** : `sudo apt install build-essential pkg-config libasound2-dev`

```
cargo build --release
```

Le programme se trouve ensuite dans `target/release`.

## Vie privée

Une fois par jour, RT Link signale à radiotools.be qu'il est utilisé. Il envoie son nom, sa version, le système et si c'est la première fois du mois. Il n'envoie ni identifiant, ni information sur la radio. L'option se coupe dans Configuration > Général, et le code est dans `src/ping.rs`.

## Contribuer et soutenir

Un problème ou une idée ? Ouvrez une *issue* en indiquant votre système et les versions de RT One et de RT Link. Vous pouvez aussi [offrir un café](https://ko-fi.com/mrmazure).

## Licence

[GPL v3](LICENSE). Les polices, les icônes et les bibliothèques incluses gardent leur propre licence.

---

## English

RT Link lets you prepare, record and present your shows away from the studio. It connects to [RT One](https://github.com/mrmazure/rtone), the free and open-source radio automation system, over the internet or a local network. It runs on Windows, Mac and Linux.

[Download](https://www.radiotools.be/rtone/down/) · [User guide](https://www.radiotools.be/rtone/wiki/en/rtlink.html) · [Website](https://www.radiotools.be/rtone/)

> RT Link is in beta. Always update RT One and RT Link together.

### Features

- **Playlists and clocks**: create, edit and generate them with RT One's rotation rules. An open playlist is reserved: other stations see it as read-only.
- **Songs**: playback, song details, cue points and file upload to the studio, with duplicate detection.
- **Voice tracking**: record straight into the playlist, between two songs.
- **Going live**: live microphone, programme return in your headphones and control of the on-air playlist. Countdowns allow for the connection delay.
- **What's on and news**: a newsroom can update its items remotely.
- **Team**: one account per person with its own permissions, and a chat with the studio.
- **Several stations**: switch between them from a menu.

The interface is available in English, French, Spanish, Italian and Japanese.

### Installation

| System | Version | How to install |
| --- | --- | --- |
| Windows | 10 or 11, 64-bit | Run the `.exe` file, no setup needed |
| Mac | macOS 11 or later, Apple Silicon or Intel | Unzip and drag RT Link to Applications |
| Linux | Ubuntu 22.04, Debian 12 or later, 64-bit | Open the `.deb` package |

### Connecting to RT One

1. In RT One, open Configuration > Remote control. Generate the token, enable the server, then create one account per person.
2. In RT Link, open Configuration > Connection. Enter the address, the port (9420 by default), the name and the password.

From outside the studio, a private network such as Tailscale or WireGuard is the safest choice: no router port needs to be opened. Other options are described in the [user guide](https://www.radiotools.be/rtone/wiki/en/rtlink.html).

### Building

You need a recent version of [Rust](https://rustup.rs/) and a C compiler:

- **Windows**: Visual Studio Build Tools, with the C++ tools
- **Mac**: `xcode-select --install`
- **Debian, Ubuntu**: `sudo apt install build-essential pkg-config libasound2-dev`

```
cargo build --release
```

The program is then in `target/release`.

### Privacy

Once a day, RT Link tells radiotools.be that it is in use. It sends its name, its version, the system and whether this is the first time this month. It sends no identifier and nothing about the station. You can turn this off in Configuration > General, and the code is in `src/ping.rs`.

### Contributing and support

Found a problem or have an idea? Open an issue with your system and your RT One and RT Link versions. You can also [buy me a coffee](https://ko-fi.com/mrmazure).

### License

[GPL v3](LICENSE). Bundled fonts, icons and libraries keep their own licenses.
