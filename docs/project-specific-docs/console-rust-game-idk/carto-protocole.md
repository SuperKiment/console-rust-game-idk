11
| Lignes | Section |
|---|---|
| 18-21 | Framing |
| 22-52 | Messages |
| 53-96 | Séquence de connexion |
| 97-107 | Règles du serveur à l'accueil |
| 108-119 | Keepalive et timeouts |
| 120-123 | Côté client |
| 124-133 | Versionnement |
| 134-136 | Points non vérifiés |
# Protocole client-serveur

> Vérifié le 2026-12-13 depuis `crates/shared/src/protocol.rs`, `crates/shared/src/net.rs`, `crates/server/src/net.rs`, `crates/server/src/game.rs`, `crates/client/src/net.rs`, `crates/client/src/state.rs`.

Un seul socket TCP par client, messages typés dans les deux sens. Les types vivent dans [shared](shared/vue-ensemble.md) ; le serveur et le client ne partagent rien d'autre.

## Framing

`crates/shared/src/net.rs` : chaque message est sérialisé avec **postcard**, puis préfixé de sa longueur sur 4 octets (`LengthDelimitedCodec`, taille max d'une trame `MAX_FRAME` = 1 Mio). `net::split(stream)` donne un `Reader::recv::<T>()` (renvoie `Ok(None)` à la fermeture) et un `Writer::send(&msg)`. `TCP_NODELAY` est activé.

## Messages

Définis dans `crates/shared/src/protocol.rs`.

| `ClientMsg` | Rôle |
|---|---|
| `Hello { version, name }` | premier message obligatoire |
| `Move(Dir)` | avance d'une tuile, ou tourne seulement si bloqué |
| `Interact(Dir)` | salue un joueur, nourrit ou caresse un animal, ouvre ou ferme une porte (`toggles_to`), lit un panneau, affiche le contenu d'un coffre, fixe le home face à un lit (`Bed`, home = position du joueur ; la nuit couche aussi le joueur, matin à 07:00 quand au moins un joueur est couché et que tous les autres joueurs en ligne sont couchés ou absents (`/afk`) : voir [carto serveur](server/carto-architecture.md), section « Actions des joueurs »), cuisine face à un feu de camp (`Campfire`), liste les recettes face à un établi (`Workbench`), liste les échanges face à un étal (`Stall`) et les potions face à un chaudron (`Cauldron`), récolte le poisson d'une nasse pleine (`FishTrapFull`) ou le miel d'une ruche pleine (`HiveFull`) ou dit l'état d'une ruche vide (`Hive`), pêche face à l'eau (`Water`, `DeepWater`), ou décrit la tuile visée |
| `Build(Dir, Tile)` / `Break(Dir)` | pose la tuile donnée (refusée si son `cost` est vide ; le client envoie la tuile choisie avec `[` / `]` parmi celles qui ont un `cost`) / casse la tuile adjacente, ou, face à un animal qui donne quelque chose (`SpeciesDef.shear`), prend son objet (mouton : 1 fibre, vache : 1 lait, poule : 1 œuf ; une fois par 5 min et par animal), ou, sur un sol nu avec une carte dans le sac, creuse (pelle requise) |
| `Chat(String)` | message public, ou commande si le texte commence par `/` (jamais diffusée, voir [carto serveur](server/carto-architecture.md), section « Commandes de chat ») ; nettoyé côté serveur : caractères cachés supprimés (`strip_hidden`, ZWJ conservé), espaces des bords retirés, 240 caractères max, ignoré s'il n'a aucun caractère visible : ni blanc, ni caché, ni marque combinante (`has_visible_char`) |
| `Ping` | keepalive toutes les 5 s ; ignoré par `Game`, il sert à réarmer le délai de lecture du serveur |
| `Mark` | signale sa position à tous : effet `Marker` sur sa tuile, et un log `System` par joueur en ligne (distance et direction calculées pour lui) ; cooldown serveur de 2 s, ignoré sans réponse dans le cooldown |
| `Throw(Dir)` | lance l'objet choisi (`Player.throw_item`, pierre par défaut) dans la direction donnée ; cooldown serveur de 500 ms (voir [carto serveur](server/carto-architecture.md), section « Actions des joueurs »). Ajouté en version 24 |

| `ServerMsg` | Rôle |
|---|---|
| `Welcome { id, name, seed }` | accepte la connexion (le nom peut être nettoyé, ou reprendre la casse d'un joueur hors ligne, voir « Règles du serveur à l'accueil ») |
| `Chunk(ChunkData)` | contenu complet d'un chunk (`CHUNK_AREA` = 1024 tuiles et biomes) |
| `TileChanged { pos, tile }` | une tuile a changé, envoyé aux joueurs qui détiennent le chunk |
| `Entities(Vec<EntityView>)` | entités proches du joueur, envoyé à chaque tick (`Look::Animal { species, tamed_by, staying, name }`, `name: Option<String>` = nom donné par `/name`) |
| `Log(LogLine)` | ligne de journal (`System`, `Info`, `Chat`, `Animal`) |
| `Effect { pos, effect }` | effet visuel éphémère |
| `Online(Vec<(String, u8)>)` | joueurs connectés `(nom, couleur)`, à chaque arrivée et départ |
| `Rejected(String)` | refus (versions différentes `protocol mismatch: server N, client M`, deuxième personnage d'un monde ancien dont l'homonyme à la casse près est en ligne `name <autre> is already online`, expulsion par l'hôte `kicked by host`, handshake invalide `bad handshake, update your client`, ou session remplacée : `name <nom> used by a new connection`) ; le serveur ferme ensuite le socket |
| `Inventory(Vec<(Item, u16)>)` | inventaire complet du joueur, envoyé au join après `Welcome`, `Weather` et `Time` (y compris session remplacée) et à chaque changement (objet ajouté ; rien si la pile est pleine) |
| `Positions(Vec<(String, Pos)>)` | position de chaque joueur en ligne (soi compris), triée par nom, même hors de la vue ; envoyée à tous chaque seconde (`POSITIONS_EVERY`), rien s'il n'y a aucun joueur. Ajouté en version 7 |
| `Weather(bool)` | météo : `true` = précipitations (pluie ou neige selon `BiomeDef.precip`), `false` = elles s'arrêtent. Ajouté en version 8. Envoyé par le serveur au join juste après `Welcome` (état courant), puis à chaque changement de météo (`Game::tick`, voir carto serveur) |
| `Time { day_ms: u32, day_len_ms: u32 }` | heure du monde : `day_ms` ms depuis minuit dans un jour de `day_len_ms` ms (phase = `day_ms / day_len_ms` : 0 = minuit, 0,25 = 06:00, 0,5 = midi, 0,75 = 18:00). Dérivée de l'horloge Unix du serveur, décalée de `Game.time_offset_ms` (`day_ms = (ms Unix + décalage) % day_len`), non sauvegardé ; `set_hour` change le décalage (`/time` de l'hôte, ou nuit passée au lit). Ajouté en version 11. Envoyé au join juste après `Weather`, puis à tous toutes les 60 s (`TIME_EVERY`) pour corriger la dérive de l'horloge client, et tout de suite après `set_hour` |
| `Health(u8)` | points de vie du joueur (au plus `MAX_HP` = 10), envoyés à lui seul au join juste après `Inventory`, puis à chaque changement (coup, régénération, évanouissement : voir [carto serveur](server/carto-architecture.md), section « Actions des joueurs »). Ajouté en version 23 |

## Séquence de connexion

```mermaid
sequenceDiagram
    participant C as Client
    participant N as Tâche connexion
    participant G as Game
    C->>N: Hello { version, name }
    alt version différente, ou Hello illisible / premier message autre que Hello
        N-->>C: Rejected(raison)
        Note over C: pas de nouvel essai
    else version identique
        N->>G: Event::Join
        G-->>C: Welcome { id, name, seed }
        G-->>C: Weather(état courant)
        G-->>C: Time { day_ms, day_len_ms }
        G-->>C: Inventory
        G-->>C: Health
        G-->>C: Log "joined" (ou "reconnected", diffusé à tous)
        opt --motd défini
            G-->>C: Log System (message d'accueil)
        end
        G-->>C: Online
        G-->>C: Chunk x N (rayon de 3 chunks)
        opt courrier hors ligne en attente
            G-->>C: Log "While you were away:" puis un Log Chat { from: "x -> nom" } par message
        end
        loop chaque tick, 20 Hz
            G-->>C: Entities
        end
        loop chaque seconde
            G-->>C: Positions
        end
        loop chaque minute
            G-->>C: Time
        end
        C->>N: Move / Interact / Build / Break / Throw / Chat
        N->>G: Event::Msg
        G-->>C: TileChanged / Log / Effect (selon l'action)
    end
```

Le point clé : trois messages sont périodiques : `Entities` (chaque tick), `Positions` (chaque seconde) et `Time` (chaque minute) ; `Weather` n'est envoyé qu'au join et au changement de météo. Les chunks ne sont envoyés qu'à l'entrée dans la zone de vue (voir [server/carto-architecture.md](server/carto-architecture.md), section « Streaming de chunks »).

## Règles du serveur à l'accueil

- `Hello` doit arriver en moins de `HELLO_TIMEOUT` (10 s), sinon la connexion est fermée en silence.
- Premier message illisible (décodage impossible) ou différent de `Hello` : `Rejected("bad handshake, update your client")` puis fermeture. Timeout du `Hello` ou connexion fermée par le client : fermeture sans message.
- Un `Hello` hors du premier message est ignoré.
- Nom : contrôles, U+2028-2029, braille vide, U+FFF9-FFFB et toute la propriété Unicode `Default_Ignorable_Code_Point` supprimés (`is_hidden_char`, `strip_hidden` ; ZWJ conservé ; sélecteurs de variante FE00-FE0F et E0100-E01EF conservés seulement derrière un caractère non blanc, ex. `❤️`) puis espaces des bords retirés, 16 caractères max, `player` si rien de visible (vide, blancs, ZWJ ou marques combinantes seuls) (`clean_name`). Un chat sans caractère visible est rejeté comme un chat vide (`has_visible_char`).
- Nom déjà connecté : la nouvelle connexion **remplace** l'ancienne (plus de suffixe `2`, `3`…). L'ancienne reçoit `Rejected("name <nom> used by a new connection")` puis est fermée ; la nouvelle reprend l'id, la position et l'orientation (les animaux apprivoisés sont liés au nom, ils suivent donc). Le `Leave` tardif de l'ancienne connexion est sans effet : `Game.players` est indexé par `ConnId`.
- Nom égal à la casse ASCII près à celui d'un joueur en ligne : même remplacement, la nouvelle connexion prend le nom en ligne, renvoyé par `Welcome`. Seule exception : si le nom demandé existe aussi tel quel parmi les joueurs hors ligne (deux personnages dans un monde ancien), refus `name <autre> is already online`.
- Nom absent des joueurs hors ligne mais égal à l'un d'eux à la casse ASCII près : le joueur reprend de même ce nom d'origine (le plus récemment parti s'il y en a plusieurs), renvoyé par `Welcome`.
- Les messages `ClientMsg` d'une connexion non enregistrée dans `Game` sont ignorés.

## Keepalive et timeouts

| Où | Délai | Effet |
|---|---|---|
| Serveur, attente de `Hello` | 10 s (`HELLO_TIMEOUT`) | connexion fermée en silence |
| Serveur, lecture | 15 s sans aucun message (`READ_TIMEOUT`) | fin de session, `Leave` : le joueur passe hors ligne, position gardée |
| Client, envoi | `Ping` toutes les 5 s (`PING_EVERY`) | garde la session vivante côté serveur |
| Client, `connect` | 5 s (`CONNECT_TIMEOUT`) | échec puis nouvel essai |
| Client, silence du serveur | 5 s (`SILENCE`) | `Disconnected`, puis reconnexion (le serveur émet `Entities` à 20 Hz) |

File d'envoi serveur par client : `mpsc::channel(SEND_QUEUE)` = 256 messages. Envoi par `try_send` ; file pleine (client gelé ou trop lent) : le joueur est déconnecté au tick suivant. La fin de la tâche d'écriture ferme aussi la lecture, et inversement.

## Côté client

`crates/client/src/net.rs` : une tâche en boucle de reconnexion (pause de 2 s). `Rejected` est le seul cas sans nouvel essai (y compris `name <nom> used by a new connection`). Une coupure détectée par le silence de 5 s ou le timeout de `connect` repart en reconnexion. À `Welcome`, `GameState` est remis à zéro (le journal est conservé). Détails dans [client/carto-architecture.md](client/carto-architecture.md).

## Versionnement

> [!WARNING]
> Tout changement incompatible de `ClientMsg`, `ServerMsg` ou de leurs types imbriqués incrémente `PROTOCOL_VERSION` (actuellement 44 : ajout des tuiles `Tile::FishTrap` et `Tile::FishTrapFull` en fin de table, un ancien client ne les décode pas ; 43 : ajout de l'objet `Item::Sapling` et de la tuile `Tile::Sapling` en fin de table, un ancien client ne les décode pas ; 42 : ajout de la tuile `Tile::Cauldron` et des objets `Item::SpeedPotion`, `Item::StrengthPotion` et `Item::StealthPotion` en fin de table, un ancien client ne les décode pas ; 41 : ajout de l'espèce `Species::Colossus` et de l'objet `Item::Stoneplate` en fin de table, un ancien client ne les décode pas ; 40 : ajout des objets `Item::Bow` et `Item::Arrow` en fin de table, un ancien client ne les décode pas ; 39 : ajout des objets `Item::Shovel` et `Item::Map` et de la tuile `Tile::Hole` en fin de table, un ancien client ne les décode pas ; 38 : ajout de l'espèce `Species::Horse` et de l'objet `Item::Saddle` en fin de table, un ancien client ne les décode pas ; 37 : ajout de l'objet `Item::Honey` et des tuiles `Tile::Hive` et `Tile::HiveFull` en fin de table, un ancien client ne les décode pas ; 36 : ajout des objets `Item::Relic` et `Item::Amulet` en fin de table, un ancien client ne les décode pas ; 35 : ajout de l'espèce `Species::Guardian` (gardien de pierre) en fin de table, un ancien client ne la décode pas ; 34 : ajout de l'objet `Item::Boat` (barque) en fin de table, un ancien client ne le décode pas ; 33 : ajout de la tuile `Tile::Stall` (étal de comptoir) en fin de table, un ancien client ne la décode pas ; 32 : ajout de l'objet `Item::Lantern` en fin de table, un ancien client ne le décode pas ; 31 : ajout des objets `Item::Iron` et `Item::Shield` en fin de table, un ancien client ne les décode pas ; 30 : ajout de la tuile `Tile::Workbench` (établi) et des objets `Item::Axe` et `Item::Pickaxe` en fin de table, un ancien client ne les décode pas ; 29 : ajout de la tuile `Tile::Scarecrow` (épouvantail) en fin de table ; 28 : ajout des objets `Item::FriedEgg` et `Item::Cake` en fin de table ; 27 : ajout des objets `Item::Milk` et `Item::Egg` en fin de table, un ancien client ne les décode pas ; 26 : ajout de l'espèce `Species::Wolf` (loup) en fin de table, un ancien client ne la décode pas ; 25 : ajout des objets `Item::Bread` et `Item::GrilledFish` en fin de table, un ancien client ne les décode pas ; 24 : ajout de `ClientMsg::Throw` en fin d'enum, un ancien serveur ne le décode pas ; 23 : ajout de `ServerMsg::Health` en fin d'enum, un ancien client ne le décode pas ; 22 : ajout des objets `Item::Seed` et `Item::Wheat` et des tuiles `Tile::Sprout` et `Tile::Wheat` en fin de table, un ancien client ne les décode pas ; 21 : ajout de l'espèce `Species::Lizard` (lézard) en fin de table, un ancien client ne la décode pas ; 20 : ajout de la tuile `Tile::Campfire` (feu de camp) en fin de table, un ancien client ne la décode pas ; 19 : ajout de la tuile `Tile::Bed` (lit) en fin de table, un ancien client ne la décode pas ; 18 : ajout des tuiles `Tile::Gate` et `Tile::OpenGate` (portail de clôture) en fin de table, un ancien client ne les décode pas ; 17 : ajout de la tuile `Tile::Path` (dallage) en fin de table, un ancien client ne la décode pas ; 16 : ajout de la tuile `Tile::Bridge` en fin de table, un ancien client ne la décode pas ; 15 : ajout de l'objet `Item::Fish` en fin de table, un ancien client ne le décode pas ; 14 : ajout des tuiles `Tile::Stump` et `Tile::PineStump` en fin de table (souche qui repousse en arbre), un ancien client ne les décode pas ; 13 : ajout de la tuile `Tile::Chest` en fin de table, un ancien client ne la décode pas ; 12 : ajout de la tuile `Tile::Torch` en fin de table et du champ `TileDef.light` (rayon de lumière), un ancien client ne décode pas la tuile ; 11 : ajout de `ServerMsg::Time` en fin d'enum ; 10 : `Look::Animal` porte `name: Option<String>` en dernier champ, affiché dans `nearby` et dans la case visée du panneau `you` ; 9 : ajout de la tuile `Tile::Sign` en fin de table (discriminant = format réseau et sauvegarde, un ancien client ne la décode pas) ; 8 : ajout de `ServerMsg::Weather` ; 7 : ajout de `ServerMsg::Positions` ; 6 : `Look::Animal` porte `staying`, affiché dans `nearby`). Postcard n'a pas de champs nommés : l'ordre des variantes et des champs est le format.

- Ajouter une variante de message : à la **fin** de l'enum, puis incrémenter la version.
- Contenu (`Tile`, `Biome`, `Species`, `Effect`, `Item`) : ces enums transitent sur le réseau (`ChunkData`, `Look`, `Effect`, `Inventory`) ; `Tile`, `Species` et `Item` sont aussi dans la sauvegarde du monde, `Biome` dans la carte explorée du client. Ajouter les lignes en **fin de table**, jamais en milieu ni en suppression. Voir [guide-ajout-contenu.md](guide-ajout-contenu.md).
- Un client dont la version diffère reçoit `Rejected` : il faut le recompiler.
- Le format de sauvegarde a sa propre version (`SAVE_VERSION`, voir [server/carto-architecture.md](server/carto-architecture.md), section « Sauvegarde »).

## Points non vérifiés

- Pas de test de compatibilité binaire entre versions du protocole (rien trouvé dans le code).
