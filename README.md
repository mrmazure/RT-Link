# RT Link

Logiciel compagnon de contrôle à distance pour **RT One** (création/édition de playlists, génération à distance, programmation et enregistrement/envoi de voice tracks via Internet ou réseau local).

## Architecture

- **Protocole** : HTTP/1.1 + JSON avec authentification par compte (`Authorization: User <nom>:<mot de passe>`, les deux encodés comme dans une adresse) ou par jeton général (`Bearer <jeton>`, tous les droits), port par défaut **`9420`**.
- **Réseau recommandé** : Tailscale / WireGuard entre le PC studio et les PC distants (chiffrement natif, pas de redirection de port requise), ou redirection de port avec DNS dynamique.

## Endpoints exposés par RT One (`app/src/remote.rs`)

| Méthode | Endpoint | Rôle |
| --- | --- | --- |
| `GET` | `/api/ping` | Vérifie que RT One est joignable (sans compte). Ne donne ni le nom de la station, ni la version. |
| `GET` | `/api/me` | Compte connecté et ses autorisations (`playlists`, `songs`, `ads`, `news` : `add`, `edit`, `delete`). `only` : les seules playlists et les seuls modèles qu'il peut modifier ou supprimer ; vide = tous. `reads` : les rubriques qu'il peut consulter (`playlists`, `songs`, `ads`, `news`) ; une rubrique fermée arrive vide dans le catalogue, et ses adresses répondent `403`. |
| `GET` | `/api/status` | État de l'antenne (titre, mode, file, encodeurs, alertes). `encoders_bad` : un encodeur est en panne. Avec aussi `me` (les droits du compte), `chat_last` (dernier message du tchat), `base_no` (change avec la base : RT Link relit alors le catalogue) et `locked` (playlists en cours de modification, et par qui). |
| `GET` | `/api/catalog?known=` | Chansons, jingles, playlists, modèles, séquences pub, événements, flux. `no` est l'empreinte de la liste ; renvoyée dans `known`, elle donne `{ "same": true }` si rien n'a changé. `lufs` : volume visé par la normalisation. Compressé (`gzip`) quand le client le demande. |
| `GET` | `/api/playlists/:id` | Une playlist complète. |
| `GET` | `/api/audio/:id` | Son d'une chanson (`12`), d'un jingle (`j12`) ou d'une ligne de playlist (`file?path=`), envoyé au fil de sa lecture. `Range` reprend un envoi coupé. Un simple nom de fichier est cherché dans les dossiers musicaux, comme à l'antenne. |
| `GET` | `/api/songs/:id`, `/api/jingles/:id` | Fiche complète d'une chanson ou d'un jingle. |
| `POST` | `/api/songs/:id`, `/api/jingles/:id` | Enregistre une fiche : `{ "sheet", "rename", "old", "force" }`. `old` : la fiche telle qu'elle a été ouverte ; seuls les champs changés depuis sont pris, et `409` (avec la fiche de RT One) si les mêmes ont été changés des deux côtés, sauf `force`. Le fichier doit être celui de la fiche, ou un son déjà envoyé. Demande le droit d'éditer les chansons. |
| `POST` | `/api/songs/:id/marks`, `/api/jingles/:id/marks` | Points de mix d'une fiche. |
| `POST` | `/api/playlists?user=&key=&post=` | Crée ou met à jour une playlist ou un modèle. `409` si elle est réservée ou a changé. `key` : la même tant que la réponse n'est pas arrivée, pour qu'un second essai ne crée pas de doublon. |
| `POST` | `/api/playlists/lock`, `unlock`, `delete` | `{ "id", "user", "post" }`. La réservation dure cinq minutes, le client la renouvelle. `post` : numéro du poste (`poste.txt`) ; le même compte sur deux ordinateurs ne partage pas ses réservations. |
| `POST` | `/api/playlists/generate` | Remplace les créneaux aléatoires, sans rien enregistrer. |
| `GET` | `/api/live?v=2` | Prise d'antenne : liaison permanente (voix, retour casque, état, file à l'antenne). Demande l'autorisation « Direct ». Une seule à la fois (`409`). |
| `POST` | `/api/library/add?name=&key=&replace=` | Reçoit un fichier et l'ajoute à la base de chansons (droit `songs.add`), ou le donne à la fiche `replace` (il faut aussi `songs.edit`). Rend la fiche. |
| `POST` | `/api/library/edit`, `delete`, `look` | `{ "ids", "set" }` : change des champs de plusieurs fiches, les supprime de la base, ou les relit telles qu'elles sont maintenant. |
| `POST` | `/api/library/cuert` | `{ "ids", "sure" }` : RT One cherche les points CueRT de ces chansons (droit `songs.edit`). Sans `sure`, rend `existing` et ne lance rien si des points seraient remplacés. `409` si une recherche est en cours. |
| `GET` | `/api/library/cuert?from=` | Avancement (`run`, `busy`, `done`, `found`) et fiches changées depuis `from`. |
| `GET` | `/api/library/csv` | La liste des chansons, comme « Exporter la liste (CSV) » de RT One. |
| `POST` | `/api/voicetracks?name=&kind=` | Reçoit un son (`VoiceTrack`, `VoiceIntro`, `File`, `Bed`) et rend la ligne de playlist prête à insérer. |
| `GET` | `/api/news?rev=` | Agendas et flashs d'informations, avec l'heure de RT One. Sans la liste si elle n'a pas changé depuis `rev`. |
| `POST` | `/api/news?key=` | Un changement, choisi par `op` : `create`, `rename`, `delete`, `copy`, `story` (nouvelle info si son `id` est 0), `points`, `drop_story`, `move_story`, `copy_story`, `pack` (intro, entre les infos, outro) et `now` (à l'antenne, autorisation « Direct »). Demande le droit `news` correspondant ; `409` si l'info ou l'habillage a changé depuis la version `rev` lue. |
| `POST` | `/api/actions/run` | `{ "id" }` : lance une action enregistrée dans RT One. Demande l'autorisation « Direct ». |

RT One vérifie lui-même chaque autorisation et répond `403` sinon ; le client relit ses droits toutes les deux secondes et grise ce qui est interdit. Un compte agit toujours sous son nom, quel que soit `user`.

Les deux programmes se compilent ensemble : un RT One d'avant ces endpoints ne convient pas.

Avec « Refuser les liaisons non chiffrées » dans RT One, tout ce qui arrive en clair par le réseau est refusé (`403`), et les pages web sont renvoyées en `https://`. Les liaisons venues du PC de RT One lui-même restent acceptées.

## Code

- `app.rs` : liaison et cadre de la fenêtre. `editor.rs` : playlists et modèles. `library.rs` : chansons. `lists.rs` : jingles, publicité, événements, flux.
- `adding.rs` : ajout de fichiers ou de dossiers à la base de RT One, doublons, modification et suppression d'une sélection. Les fichiers sont lus et comparés ici : un doublon ne part que si on le demande.
- `batch.rs` : élaborer un modèle pour plusieurs journées (`POST /api/playlists/batch`). RT One crée une playlist datée par jour ; la liste ne montre ensuite que celles-là, jusqu'à « Afficher toutes les playlists ».
- Corbeille (icône à côté des onglets, `kind` « Trashed ») : RT One y met chaque jour les playlists expirées ; le clic droit les remet ailleurs. L'option se règle dans RT One.
- `rotation.rs` : chansons en rouge, trop proches d'un autre passage à la place visée (`POST /api/rotation`, calculé par RT One), masquées par le filtre « Exclure les chansons récemment diffusées... ». Affichage partagé : `one/src/clash.rs`.
- `one/src/columns.rs` : choix des colonnes de la liste des chansons, le même fichier que dans RT One. Le choix est gardé sur ce PC (`ConnCfg::song_columns`), comme la colonne de droite du Direct réduite (`side_closed`).
- `cue.rs` : « Récupérer CueRT » pour une sélection. La recherche se fait dans RT One, qui a les fichiers.
- `news.rs` : Agenda / News. RT One garde tout (`app/src/news_link.rs`) ; chaque geste lui est demandé, puis la liste est relue. Une info changée des deux côtés : la version d'ici l'emporte, et un message dit ce qu'elle remplace. Les changements tapés s'enregistrent tout seuls. `one/src/story.rs` (une info, ses dates et ses jours) est le même fichier que dans RT One, à garder identique.
- Actions : `one/src/command.rs` et `action_list.rs` sont les mêmes fichiers que dans RT One, à garder identiques. Le menu « Actions » lance celles enregistrées dans RT One ; les messages à l'animateur arrivent par `/api/status`. « Lancer un programme » ne se choisit que dans RT One, qui le retire s'il vient d'ici.
- Laissés à RT One seul, par choix : import CSV, calcul groupé des points de mix, vérification de l'archive.
- `one/` : les fenêtres de RT One, reprises telles quelles (propriétés, éditeur de mix, voice track, enregistreur), avec son apparence et tout ce qui touche au son. Chaque fichier porte le nom de celui dont il vient dans `RT One/app/src` : une correction faite là-bas est à reporter ici. Écrits pour RT Link : `app.rs` (ce qui entoure les fenêtres), `remote.rs` (sons reçus au fil de l'eau), `model.rs` (réduit au nécessaire), `engine.rs`, `logger.rs`.
- `bridge.rs` : relie ces fenêtres à la playlist ouverte et à la liaison. Dans une playlist, un son de ce PC ne part **jamais** sans clic (« Envoyer les nouveaux fichiers », ou « Sauver » qui le demande) : on peut s'être trompé de fichier, et l'envoi consomme des données. La sauvegarde attend qu'il soit arrivé. Seule la vue Direct envoie tout de suite. Ce qui n'est pas parti est noté dans `pending_uploads.json` (`note_unsent`), rappelé à la fermeture et reproposé au démarrage.
- `draft.rs` : copie de secours de la playlist modifiée (`brouillon.json`, au plus une écriture par seconde), effacée quand elle est sauvée ou abandonnée. Encore là au démarrage, elle est reproposée avec les fichiers ; une playlist changée entre-temps dans RT One n'est jamais écrasée sans question.
- `live.rs` : prise d'antenne (micro, retour casque, compteurs) et vue Direct. `air.rs` : la file à l'antenne, modifiable comme une playlist.
- `kit.rs` : champs et petites fenêtres repris de RT One.
- `one/src/pick.rs` : fenêtres « Ouvrir » et « Enregistrer sous », hors du fil de l'écran. Même fichier que dans RT One, à garder identique. Ne jamais rappeler `rfd::FileDialog` directement : il bloque tout, micro compris.
- `secret.rs` : les mots de passe de `config.json` sont chiffrés, avec une clé gardée dans le coffre du système (Windows : Gestionnaire d'identification). Copié sur un autre PC, le fichier demande de les retaper. Si le coffre ne répond pas, ils restent en clair, et Configuration > Connexion le dit.
- Une adresse tapée sans rien devant est chiffrée : RT One l'accepte sur le même port (`ConnCfg::base_url`). `http://` tapé exprès garde une liaison en clair, avec un avertissement sauf par Tailscale. Seule l'adresse de ce PC (`127.0.0.1`, `localhost`) reste en clair d'office.
- `relay.rs` : les réponses de RT One sont écrites en français ; elles se traduisent ici, d'après leur texte. Tout nouveau message de RT One doit y être ajouté : un test relit son code et liste les oublis.
- `draft.rs` : copie de secours de la playlist. « Plus tard » la met de côté (`brouillon-attente-*.json`) ; elle est reproposée au démarrage suivant, ou en passant sur sa radio.
- `tls.rs` : adresses en https, pour les demandes comme pour le Direct. Un certificat inconnu (celui de RT One est fait par lui-même) n'est accepté qu'après accord, et retenu avec son serveur (`certs` : « serveur:port EMPREINTE ») : accepté pour une radio, il ne vaut rien pour une autre. Configuration > Connexion les montre et permet de les retirer.
- Envois : deux fichiers à la fois, lus à mesure. « Se reconnecter » au même RT One, avec le même compte, reprend ce qui était en route.
- `client.rs`, `protocol.rs`, `item.rs` : requêtes, données reçues, lignes de playlist.

Les réglages sont dans `%APPDATA%/RT Link/config.json`, les voix enregistrées dans `%APPDATA%/RT Link/VoiceTracks`.

## File à l'antenne (vue Direct)

- Un fichier de ce PC part tout de suite, avec sa barre d'avancement dans la ligne, puis « Reçu ». RT One ne reçoit la ligne qu'une fois le fichier entièrement arrivé : si son tour passe avant, la suite s'enchaîne sans lui.
- Trame `16` de RT One : l'accès au direct est retiré (texte à afficher). RT Link coupe le micro et n'essaie pas de se reconnecter.

Trames `[type u8][longueur u32 LE][JSON]` sur `/api/live?v=2`. RT One répond l'en-tête `X-RT-Live: 2` ; sans lui, il est trop ancien et seuls le micro et « Suivant » marchent.

- `14`, RT One → RT Link : les 20 premières lignes, l'objet en cours et l'historique, à chaque changement.
- `7`, RT Link → RT One : `{ seq, base, rows, current }`. `base` : numéros des lignes d'où l'on part ; `rows` : la liste voulue, avec le contenu des seules lignes changées. RT One n'applique que la différence (`RT One/app/src/air_link.rs`) : un titre passé entre-temps ne revient pas. Une modification à la fois ; `ack` la confirme. Sans confirmation (liaison coupée, ou dix secondes sans réponse), la liste de RT One fait foi, et un message le dit.
- `8`, RT Link → RT One : un bouton, `{ what, on, id, items }`.
- `15`, RT One → RT Link : le spectre de l'objet en cours, une fois par objet (environ 5 Ko par chanson, jamais le fichier). Pas du JSON : numéro de l'objet (u64 LE), puis une crête par octet, 20 par seconde.

L'éditeur, ses menus et les fenêtres de `one/` servent aux deux listes : `App::on_air` met la file à la place de la playlist ouverte le temps d'un appel (`in_air`).

Essai complet : `RT_LINK_ESSAI=dossier cargo test antenne_reelle -- --ignored`, avec un vrai RT One d'essai. Jamais avec celui de l'antenne : il vide sa file.

Les raccourcis de l'éditeur (Suppr, Ctrl+C, Ctrl+X, Ctrl+V) agissent aussi sur cette file ; Ctrl+Z y remet les lignes éliminées, près de leurs voisines d'avant. Un second appui sur SUIVANT dans la demi-seconde est ignoré.

## Essayer sans toucher à l'antenne

Dans `RT One/app`, `cargo test serveur_demo -- --ignored` ouvre pendant dix minutes un faux RT One (port 39420, jeton `essai`, comptes `Zoé`, `Lecteur`, `Créateur` et `Fiches`, mot de passe `été`). Ici, `cargo test parcours -- --ignored` y fait un parcours complet, et `cargo test fenetres -- --ignored` essaie les fenêtres (à lancer l'un après l'autre). `RT_SONS=dossier` fait utiliser de vrais sons au faux RT One.

Capture d'écran : `rt-link --screenshot vue.png --open songs --size 1440x860 --click x,y`.

## Compiler l'exécutable (release)

```bash
cargo build --release
```

## Lancer en développement

```bash
cargo run
```

## Configuration, journaux, mises à jour

- `src/config.rs` : les pages travaillent sur une copie (`Form`) ; rien ne s'applique avant « Sauver ». Quitter la page ou le programme avec des changements pose la question.
- `one/src/logger.rs` : un journal par jour dans `RT Link/logs` (`rt-link-AAAA-MM-JJ.log`, et `rt-link-errors-…` pour les erreurs et les plantages).
- `src/bug_report.rs` : même adresse que RT One ; la description commence par « [RT Link version] ».
- `src/load.rs` : CPU et RAM de l'ordinateur de RT Link, à droite de la barre d'état, relevés toutes les 2 s. Même fichier que dans RT One. Orange dès 75 % (CPU) ou 80 % (RAM), rouge dès 90 %.
- `src/updater.rs` : `version.php?app=rtlink`, champs `rtlink_win_*`, `rtlink_mac_*` et `rtlink_linux_*` (fichier `rtlink_linux_<version>.deb`). La version comparée est celle de `Cargo.toml` : l'augmenter avant de publier.
