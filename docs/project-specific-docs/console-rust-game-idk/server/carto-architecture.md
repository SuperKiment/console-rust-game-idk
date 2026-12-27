17
| Lignes | Section |
|---|---|
| 22-36 | Modules |
| 37-59 | Boucle de jeu |
| 60-79 | — Tick (20 Hz) |
| 80-99 | — Actions des joueurs |
| 100-133 | — Commandes de chat |
| 134-151 | — Console de l'hôte (stdin) |
| 152-161 | — Animaux et index de tuiles |
| 162-178 | — Sessions et déconnexions |
| 179-213 | Monde par chunks |
| 214-220 | — Streaming de chunks |
| 221-243 | IA des animaux (paramétrique) |
| 244-251 | — Nourrir et reproduction |
| 252-284 | Sauvegarde |
| 285-289 | Docs liées |
# Serveur : architecture

> Vérifié le 2026-11-28 depuis `crates/server/src/` (`lib.rs`, `main.rs`, `net.rs`, `game.rs`, `ai.rs`, `save.rs`, `rng.rs`, `world/`). Fiche : [vue-ensemble.md](vue-ensemble.md).

## Modules

| Fichier | Rôle |
|---|---|
| `src/main.rs` | arguments `clap`, journalisation, `TcpListener`, signaux d'arrêt (ctrl-c, SIGTERM, SIGHUP) |
| `src/lib.rs` | `run()` : boucle principale, chargement, autosauvegarde, `/save` de la console, tâche de lecture de stdin (`read_console`) |
| `src/net.rs` | `accept_loop`, une tâche par connexion, pont vers `Game` par canaux |
| `src/game.rs` | `Game` : joueurs, animaux, actions, tick, envoi des messages |
| `src/commands.rs` | commandes de chat (`/help`, `/who`, `/seen`, `/afk`, `/me`, `/roll`, `/msg`, `/r`, `/tp`, `/sethome`, `/home`, `/spawn`, `/back`, `/release`, `/pets`, `/name`, `/sign`, `/throw`, `/cook`, `/craft`, `/trade`, `/eat`, `/give`, `/put`, `/take`), table `COMMANDS` ; `console` : commandes de l'hôte |
| `src/ai.rs` | comportement des animaux, caresses et apprivoisement |
| `src/world/mod.rs` | `World` : chunks en mémoire, apparitions, persistance |
| `src/world/generator.rs`, `noise.rs` | génération procédurale (bruit de valeur fractal) |
| `src/save.rs` | `SaveData`, lecture et écriture de `world.bin` |
| `src/rng.rs` | PRNG et hachage déterministes (SplitMix64), sans dépendance externe |

## Boucle de jeu

Une seule tâche possède `Game` : pas de verrou, tout changement passe par `Game::event` ou `Game::tick`. Les tâches réseau n'y touchent que par canaux `mpsc` : `events` non borné (réseau vers jeu), file d'envoi par joueur bornée à `SEND_QUEUE` = 256 messages (jeu vers réseau).

```mermaid
flowchart LR
    acc["accept_loop"] -->|"spawn par connexion"| conn["tâche connexion<br/>lit ClientMsg"]
    conn -->|"Event::Join, Msg, Leave"| ev(("canal events"))
    ev --> loop["run() : tokio::select"]
    loop --> game["Game"]
    game -->|"ServerMsg par joueur"| out(("canal tx du joueur"))
    out --> wr["tâche écriture<br/>Writer::send"]
```

`run()` (`crates/server/src/lib.rs`) attend dans un `tokio::select!` :

| Source | Action |
|---|---|
| `tick` (50 ms) | `game.tick()` ; `MissedTickBehavior::Skip` |
| canal `events` | `game.event()` |
| `autosave` (60 s) | `to_save()` dans la boucle, écriture dans `spawn_blocking` (voir « Sauvegarde ») |
| `shutdown` | sort de la boucle, attend l'écriture en cours, sauvegarde finale synchrone |

### Tick (20 Hz)

`Game::tick` (`TICK` = 50 ms) enchaîne, dans cet ordre :

1. **Lever du jour** : s'il fait jour (`!is_night`), `asleep = false` pour tous les joueurs.
2. **Mouvements** : exécute le `pending_move` des joueurs dont `next_move` est échu.
3. **Repousse** : `grow_back` traite les entrées échues de `Game.regrow` (`Vec<(Instant, Pos)>`, non sauvegardé). Si la tuile a toujours un `TileDef::regrow`, `set_tile` la remplace par la tuile cible (`TileChanged` aux joueurs qui ont le chunk). Si un joueur ou un animal l'occupe et que la cible n'est pas praticable (`BerryBush`), l'entrée est reportée de `REGROW_RETRY` (10 s). Une tuile changée entre-temps : entrée oubliée. Les entrées naissent dans `break_tile`, `build` et au broutage (`ai::act`) via `schedule_regrow`, et au chargement (`from_save`, délai complet). Irrigation : `schedule_regrow` divise par 2 le délai d'un `Tile::Sprout` s'il y a de l'eau (`Water` ou `DeepWater`) dans le carré de rayon `IRRIGATION_RADIUS` (3, soit 7×7) autour de lui ; calculé à la planification seulement, donc de l'eau qui change ensuite ne modifie pas l'échéance.
4. **Régénération** : tout joueur avec `hp < MAX_HP` et `now >= Player.next_heal` regagne 1 PV, `next_heal = now + heal_every(sac)` (`HEAL_EVERY` = 10 s, `AMULET_HEAL_EVERY` = 5 s avec `Item::Amulet` dans le sac, sans cumul), puis `send_health`.
5. **AFK automatique** : tout joueur non absent dont `Player.last_active` (dernière action reçue par `handle`, hors `Hello` et `Ping` ; non sauvegardé) date de `AFK_AFTER` (5 min) ou plus passe absent via `Game::set_away` (même effet que `/afk`).
6. **Rôdeurs** : `Game::prowl`, toutes les `PROWL_EVERY` (15 s, `Game.next_prowl`). Un rôdeur est un animal dont l'espèce est le `BiomeDef.prowler` d'un biome (`is_prowler`). La nuit, pour chaque joueur ni couché ni absent qui a moins de `MAX_PROWLERS` (2) rôdeurs sauvages à 40 tuiles (`PROWL_COUNT_RADIUS`), `spawn_prowler` tire `PROWL_TRIES` (8) positions à 12 à 20 tuiles (`PROWL_DIST`) et insère le `prowler` du biome (`World::biome`) sur la première libre (`ai::free`), à 12 tuiles ou plus de tous les joueurs et non éclairée (`Game::is_lit` : une source `TileDef::light` à portée). De jour, tous les rôdeurs sans maître sont retirés (`remove_animal`).
7. **IA** : `ai::step`.
8. **Streaming de chunks** : `stream_chunks` pour chaque joueur.
9. **Entités** : `send_entities` envoie à chaque joueur les entités à moins de `VIEW_TILES` (96 tuiles). Le filtre par distance passe avant le clonage : seules les entités visibles sont copiées.
10. **Positions** : toutes les `POSITIONS_EVERY` (1 s), `broadcast_positions` envoie à tous `ServerMsg::Positions` (nom, position de chaque joueur, triés par nom).
11. **Météo** : à `Game.next_weather`, bascule `Game.raining` (non sauvegardé, temps clair au démarrage), tire la durée suivante avec `Game.rng` (`CLEAR_SECS` 300 à 900 s, `RAIN_SECS` 180 à 600 s), envoie à tous `ServerMsg::Weather` et un log Système (« It starts raining. » / « The rain stops. »).
12. **Heure** : à `Game.next_time`, toutes les `TIME_EVERY` (60 s), envoie à tous `ServerMsg::Time` (`day_ms` calculé par `Game::day_ms` depuis l'horloge Unix, jour de `Game.day_len`, option `--day-length`, défaut `DAY_LEN` = 20 min). Rien n'est sauvegardé.
13. **File pleine** : un joueur dont la file d'envoi a débordé pendant le tick est déconnecté (`leave`), voir « Sessions et déconnexions ».

Un `Move` reçu hors cooldown (`MOVE_COOLDOWN` = 90 ms) s'exécute tout de suite dans `handle`. `try_move` accepte une tuile praticable, ou `Water` / `DeepWater` si le sac contient `Item::Boat` ou si le joueur est déjà sur l'eau (barque perdue : il rentre à la nage). `ai::free` et `nearest_walkable` ignorent la barque : téléport vers l'eau refusé, reconnexion sur la tuile praticable la plus proche (rayon `MAX_SPAWN_SEARCH` = 32 ; au-delà, le joueur reste sur l'eau). Sans barque, un joueur déjà sur l'eau peut aller sur toute case d'eau voisine. Sinon, il est mémorisé en `pending_move` (un seul, le dernier) pour le prochain tick.

### Actions des joueurs

Dans `Game::handle` : `Interact`, `Build`, `Break` visent la tuile adjacente dans la direction donnée ; `Throw` tire dans cette direction (voir « Lancer » plus bas). `Build(dir, tile)` refuse une tuile sans `cost` (« You can't build that. »), sinon pose `tile` (le client envoie la tuile choisie avec `[` / `]`) sur une tuile praticable, libre de joueur et d'animal (exceptions : `Bridge` exige une cible `Tile::Water`, ni `DeepWater` ni terrain ; refus identique « You can't build there. » ; `Sprout` exige `Grass`, `TallGrass`, `Dirt`, ou `Sand` irrigué (`near_water`), et un refus dû au sol dit « Seeds need grass, dirt or sand near water. »), et consomme son `cost` (`remove_items`, tout ou rien ; 1 pierre pour `Wall`), rend l'objet `drops` de la tuile remplacée (portail ouvert, pont, dallage, fleurs… ; pas son `bonus` ; pile pleine : perdu, « Your bag is full of wood. ») puis envoie l'inventaire. Coût manquant : tuile inchangée, journal « You need 1 stone. ». `Break` utilise `breaks_into` de la définition de la tuile ; si la définition a un `drops`, `add_item` ajoute 1 objet à `Player.inventory` et le journal dit « You break the tree and get 1 wood. ». Outil : si le sac contient `TileDef::tool` (`Axe` pour `Tree` et `Pine`, `Pickaxe` pour `Rock`), un second `add_item` ; le journal donne le nombre reçu (« get 2 wood. », ou « get 1 wood. » avec une pile à 998). Pile pleine (`MAX_STACK` = 999) : objet perdu, journal « Your bag is full of wood. ». Bonus : ensuite (même si la pile de `drops` est pleine), si la définition a `bonus = Some((item, n))` et `rng.below(n) == 0`, `add_item` + `send_inventory` + « You also find 1 seed. » (pile pleine : « Your bag is full of seed. »). Puis de même pour `tool_bonus` si le sac contient `TileDef::tool` (`Rock` avec `Pickaxe` : `Iron`, 1 chance sur 6, « You also find 1 iron. »). Tonte, traite, œuf : en tête de `break_tile`, si `animal_at(cible)` est une espèce avec `SpeciesDef.shear = Some(Shear { item, done, wait })` (mouton, vache, poule), `Game::shear` remplace le cassage (la tuile dessous reste intacte) : `now >= Animal.next_shear` (non sauvegardé) → `add_item`, `next_shear = now + SHEAR_COOLDOWN` (300 s, commun aux espèces), `send_inventory`, « You {done} and get 1 {objet}. » ; sac plein : « Your bag is full of {objet}. » sans délai ; trop tôt : `wait` (« The sheep's wool has not grown back yet. », « The cow has no milk yet. », « The chicken has no egg yet. »). Autres espèces : cassage de la tuile inchangé. `set_tile` notifie par `TileChanged` les joueurs qui détiennent le chunk, plus un effet `Dust`.

`Mark` (sans cible) : si `now >= Player.next_mark` (`MARK_COOLDOWN` = 2 s, sinon ignoré sans log ni effet), émet l'effet `Marker` sur la tuile du joueur puis envoie à chaque joueur en ligne un log `System` : « You mark your position (x, y). » pour l'émetteur, « alice is at (x, y), 42 tiles NE. » pour les autres (distance `Pos::dist`, direction `Pos::compass` du destinataire vers l'émetteur ; « alice is right here. » si distance < 2).

Avant `Interact`, `Build`, `Break` ou `Throw`, un `pending_move` éventuel est appliqué immédiatement (`try_move`, cooldown ignoré pour ce move, `next_move` remis à jour) : l'action part de la position que le client croit avoir, l'ordre d'envoi est respecté. `Interact` cherche d'abord un joueur sur la tuile visée (salut), puis un animal (nourrit, sinon caresse : voir « IA des animaux ») : un animal peut partager la tuile d'un joueur. Sinon, si la tuile a `toggles_to` (porte, portail), `set_tile` la bascule et le journal dit « You open the <nom de la tuile avant> » si la tuile obtenue est praticable, sinon « You close the <nom de la tuile après> » (« You open the door. », « You close the gate. ») ; sinon, si la tuile est un `Sign`, le journal dit `Sign: "<texte>"` (« The sign is blank. » sans texte) ; sinon, si c'est un `Chest`, `Chest: 3 wood, 2 stone.` (ordre du contenu) ou « The chest is empty. » ; sinon, si c'est un `Bed`, `Player.home = Some(pos)` (position du joueur, le lit est un obstacle ; même effet que `/sethome`) et « Home set by the bed at x, y. » ; la nuit (`is_night`), en plus `Player.asleep = true` (non sauvegardé) puis `try_sleep` : la nuit seulement (`is_night`, sinon rien), si au moins un joueur est couché et que tous sont couchés ou absents (`asleep || away`), `set_hour(7)`, tous `asleep = false` et diffusion « Everyone sleeps. Morning comes. » (renvoie `true`), sinon la branche lit diffuse « <nom> goes to bed (n/total asleep). » (une seule fois : déjà couché, `e` répond seulement « You are already in bed. » et rappelle `try_sleep`) (n compte les joueurs `asleep || away`) ; `asleep` repasse à `false` quand `try_move` déplace réellement le joueur, dans `throw` si le lancer part (un lancer refusé ou ignoré ne change rien), dans `teleport_player`, dans `break_tile` si la tuile cassée est un `Bed` (tout joueur à 1 tuile du lit en ligne droite, `Dir::ALL`, même couché dans un autre lit) et dans `tick` dès qu'il fait jour ; `leave` rappelle `try_sleep` s'il reste des joueurs (la nuit, le dernier éveillé qui part amène le matin ; de jour, sans effet sur l'heure, même si le tick n'a pas encore relevé les joueurs) ; sinon, si c'est un `Campfire`, cuisine (`Game::make(conn, &CAMPFIRE, fire, None)` ; `/cook <plat>` passe `Some(plat)` et ne considère que cette recette ; `make` est générique sur une `Station` : tuile, verbe, en-tête de liste, table de recettes) : première recette de `RECIPES` (dans l'ordre : `Cake`, `Bread`, `GrilledFish`, `FriedEgg`) que le sac couvre, retirée par `remove_items` sur une copie du sac, puis `add_item` du résultat, `send_inventory`, effet `Dust` sur le feu et « You cook 1 bread. » ; pile du résultat pleine : « Your bag is full of bread. », rien n'est consommé ; aucune recette couverte : « Cook here: 2 wheat and 1 milk and 1 egg (cake), 2 wheat (bread), 1 fish (grilled-fish), 1 egg (fried-egg). » (texte construit depuis `RECIPES`, par `list_recipes`) ; sinon, si c'est un `Workbench` ou un `Stall`, `list_recipes` de sa station (`WORKBENCH`, `STALL`) seulement : « Craft here: 2 wood and 3 stone (axe), 3 wood and 3 stone (pickaxe), 3 iron and 2 wood (shield), 2 iron and 1 fiber (lantern), 8 wood and 4 fiber (boat). » (table `CRAFTS`), `e` ne fabrique jamais (`/craft <objet>` passe par `Game::make`) ; sinon, si la tuile est `Water` ou `DeepWater`, pêche : si `now < Player.next_fish` (`FISH_COOLDOWN` = 1 s, champ non sauvegardé), ignoré sans log ni tirage ; sinon `next_fish = now + FISH_COOLDOWN` puis `rng.below(odds) == 0` (`odds` = 2 s'il pleut (`Game::raining`), sinon 3 : 1 chance sur 2 ou sur 3) → face à `DeepWater`, 1 prise sur `IRON_CATCH_ODDS` (6) donne `Item::Iron` (« You fish up 1 iron. ») ; sinon `add_item` d'un `Item::Fish` + `send_inventory` + « You catch a fish. » (pile pleine : « Your bag is full of fish. »), sinon « Nothing bites. » (au plus une tentative par seconde ; portes, coffres et salut restent sans délai) ; sinon « X ahead. ».

`Chat` : caractères cachés supprimés (`is_hidden_char`, ZWJ conservé), `trim`, 240 caractères max (`MAX_CHAT`), message ignoré s'il n'a aucun caractère visible (`has_visible_char` : vide, blancs, caractères cachés, ZWJ ou marques combinantes seuls) ; diffusé à tous en `Log(Chat)`, sauf s'il commence par `/` (voir « Commandes de chat »).

**Lancer** : `Game::throw(conn, dir, now)` est ignoré avant `Player.next_throw` (`THROW_COOLDOWN` = 500 ms, compté dès la tentative, même sans objet). Il retire 1 `Player.throw_item` (`Item::Stone` à la connexion, non sauvegardé, non repris au remplacement de session) par `remove_items`, sinon « You have no stone to throw. », puis envoie l'inventaire. L'objet avance de 1 à `THROW_RANGE` (6) tuiles ; à chaque tuile, dans l'ordre : joueur (impact), animal (impact), tuile non praticable autre que `Water` / `DeepWater` (arrêt). Effet `Dust` sur la dernière tuile atteinte, obstacle ou cible compris, émis avant l'impact. Sans impact : objet perdu (pas d'objets au sol), « Your stone hits nothing. ». Impact joueur : si `ItemDef.damage > 0`, `hurt` → « You hit bob with a stone. » / « alice hits you with a stone. », ou « Your stone misses bob. » si la cible est invulnérable ; sinon l'objet va dans son sac → « You toss a berry to bob. » / « alice tosses you a berry. », pile pleine : objet perdu, « bob's bag is full. ». Impact animal : si l'objet est son aliment et `Animal::can_eat`, repas comme `ai::pet` (`fed_until = now + FED_FOR`, effet `Heart`, « The dog eats the berry. ») ; sinon, si `damage > 0` et que l'animal est apprivoisé (par n'importe qui), « Rex dodges the stone. » (sans nom : « The dog dodges the stone. ») sans autre effet ; sinon, adversaire (`Ai.hp > 0`) : si `damage > 0`, `Animal.hp` perd `damage` (« Your stone chips the guardian (14/16). »), sinon « Your berry bounces off the guardian. », jamais de `scared_until` ; à 0 PV, `destroy_foe` : `remove_animal`, effet `Dust`, « The guardian crumbles to dust. » aux joueurs à `HEAR_RADIUS` (10) tuiles ou moins, et `RUBBLE_IRON` = 2 fers et 1 `Item::Relic` à l'auteur du dernier coup (« You find 2 iron and 1 relic in the rubble. » ; seul ce qui tient dans les piles est donné et cité, « Your bag is full of iron. » si les deux sont pleines) ; sinon, pour un animal, « Your stone hits the cow. » (nom donné : « Your stone hits Rex. ») et, si `damage > 0`, `Animal.scared_until = now + SCARED_FOR` (8 s) et `next_step = now` (l'animal détale, voir « IA des animaux ») ; un objet sans dégât n'a pas d'autre effet.

**Météo au join** : `join` envoie `ServerMsg::Weather(raining)` juste après `Welcome`, puis `ServerMsg::Time`.

**Inventaire** : `Player.inventory` est un `Inventory` (`Vec<(Item, u16)>`, une pile par objet, ordre d'obtention). Il suit le joueur dans `offline` (`leave` le sauve, `join` le restaure) et dans le remplacement de session ; `Player.home` (`Option<Pos>`, `/sethome`) suit exactement le même chemin. Envoyé au client par `send_inventory` (`ServerMsg::Inventory`) au `Welcome` et à chaque changement.

**Points de vie** : `Player.hp` (`MAX_HP` = 10 à la connexion, non sauvegardé, repris au remplacement de session ; un départ puis un retour les remet au maximum), envoyé par `send_health` (`ServerMsg::Health`) au join et à chaque changement. Toute source de dégâts passe par `Game::hurt(conn, damage, now, logs) -> bool` : `false` sans effet si le joueur est inconnu ou si le dernier coup (`last_hurt`) date de moins de `HURT_COOLDOWN` (1 s) ; sinon `hp` diminue de `damage` moins le plus grand `ItemDef.armor` du sac (pas de cumul, au moins 1 PV perdu ; `Shield` = 1), saturé à 0, `next_heal = now + heal_every(sac)` (voir « Régénération »), `asleep = false`, effet `Dust` sur sa tuile, `send_health`, envoi de `logs` (messages du coup pour chaque joueur concerné, donc toujours avant l'annonce d'un évanouissement), `true`. À 0 PV, évanouissement (`pass_out`) : `teleport_player` (donc `/back` alimenté) vers `nearest_walkable(home, sinon spawn_point())` (une tuile voisine libre si un autre joueur ou un animal y est), `hp = MAX_HP`, `send_health`, log `System` à tous « alice passes out and wakes up at home. » (« at the spawn point. » sans home) ; sac intact. Sources : `try_move` contre un `Tile::Cactus` retire 1 PV, avec « Ouch! The cactus stings. » si le coup porte (`x` sur un cactus ne blesse pas) ; un objet lancé retire `ItemDef.damage` PV (voir « Lancer ») ; une morsure (`ai::act`) retire `Ai.bite` PV (loup : 2), avec « The wolf bites you! » (voir « IA des animaux »).

Les animaux ne bloquent jamais un joueur, sauf un adversaire (`Ai.hp` > 0) : `try_move` vers sa case tourne seulement le joueur, comme face à un mur, pour pouvoir le viser au contact ; un joueur déjà sur cette case peut en sortir. À l'inverse, un joueur bloque les animaux.

### Commandes de chat

Un message de chat nettoyé qui commence par `/` est une commande, jamais diffusé tel quel : `handle` appelle `commands::run(game, conn, ligne_sans_slash)`. Le nom (1er mot) est insensible à la casse ; `/` seul vaut `/help`. Les réponses passent par les `LogKind` existants (`tell`, `broadcast_log`), sans changement de protocole ni de client.

| Commande | Effet |
|---|---|
| `/help` | une ligne `Info` par entrée de `COMMANDS` : `/<usage> — <help>` |
| `/who` | une ligne `Info` par joueur en ligne, triée par nom : distance (`Pos::dist`) et secteur (`Pos::compass`, 8 directions, `here` sous 2 tuiles), suffixe ` (away)` après le nom si `Player.away`, puis ` (asleep)` si `Player.asleep` |
| `/afk` | bascule `Player.away` (non sauvegardé) : `Game::set_away` (`Info` à tous `* alice is away.`, puis `try_sleep`, aussi appelé par le tick après `AFK_AFTER` sans action) ; si déjà absent, `Game::back_from_away` → `* alice is back.` ; après `away = true`, `try_sleep` (un joueur absent compte comme couché : la nuit, ça peut amener le matin) ; `back_from_away` est aussi appelé par `try_move` (déplacement réel), par `throw` (lancer effectif) et par un `Chat` public (pas une commande `/`) |
| `/seen <nom>` | nom exact (espaces permis, casse ASCII ignorée) : en ligne → « X is online. » ; dans `game.offline` (le nom écrit exactement gagne) → « X was last seen 2 h ago. » (`ago` : min, h, days ; moins de 60 s : « X left just now. ») ; inconnu → « Nobody named X has played here. » |
| `/me <action>` | `Info` à tous : `* alice <action>` |
| `/roll [n]` | `Info` à tous : `* alice rolls 4 (1-6)` (n de 2 à 1000, 6 par défaut) |
| `/msg <nom> <texte>` | `Chat { from: "alice -> bob" }` à l'expéditeur et au destinataire (une copie si message à soi-même) ; le destinataire est le plus long nom en ligne suivi d'un espace, casse ASCII ignorée (les noms peuvent en contenir) ; mémorise l'expéditeur dans `Player::last_msg_from` du destinataire (non sauvegardé) ; si personne en ligne ne correspond, même recherche parmi les clés de `Game.offline` (à longueur égale, le nom écrit exactement gagne : monde ancien avec « bob » et « Bob ») : le message est empilé dans `Game.mail` (au plus `MAX_MAIL` = 20 par joueur, le plus ancien est retiré ; sauvegardé depuis la v8, champ `mail`) et l'expéditeur reçoit « <Nom> is offline, they will get your message when they join. » |
| `/r <texte>` | répond au dernier expéditeur de `/msg` (`last_msg_from`) en rappelant `msg` avec `"<nom> <texte>"` ; « Nobody sent you a private message. » si `None`, « No player named X online. » si X est inconnu ; s'il est parti, le message passe par le courrier hors ligne de `msg` |
| `/tp <nom>` | nom = tout l'argument (espaces permis), casse ASCII ignorée ; place le joueur sur la 1re tuile voisine libre de la cible (`Game::free_spot_near`, même règle que le retour des animaux apprivoisés), annule `pending_move`, effet `Dust`, log Info aux deux ; refus : « No player named X online. », « You are already here. », « No room next to X. ». Chunks et position suivent au tick suivant |
| `/sethome` | `Player.home = Some(pos)` (un seul home, écrasé) ; « Home set at x, y. » ; sur `Water` ou `DeepWater` : « You can't live on the water. », home inchangé (`Interact` face à un `Bed` fait de même) |
| `/home` | déjà sur la tuile visée : « You are already home. » (sans home : « You are already at the spawn point. »), ni téléportation ni effet. Sinon destination (`landing`) = tuile du home si libre (`ai::free`), sinon 1re voisine libre (`Game::free_spot_near`) ; si le home est sur l'eau, la recherche part de `Game::nearest_walkable(home)`, la rive ; `teleport_player` + effet `Dust` ; « You go home. » ; aucune tuile : « Your home is blocked. ». Sans home : `world.spawn_point()` même règle, « No home set, back to spawn. » (« The spawn point is blocked. » si rien de libre) ; partie commune dans `go_to(game, conn, target, blocked, already, done)` |
| `/spawn` | `go_to` vers `world.spawn_point()` (même avec un home posé) : « You go to the spawn point. », « You are already at the spawn point. », « The spawn point is blocked. » ; alimente `/back` comme tout `teleport_player` |
| `/back` | `Player.back` (`Option<Pos>`, non sauvegardé, `None` à la connexion) : position quittée au dernier téléport, posée par `Game::teleport_player` (`/tp`, `/home`, `/spawn`, `/back`, `/tp` de la console, évanouissement). `None` : « Nowhere to go back to. ». Sinon destination = `landing` (même règle que `/home`, donc la rive pour un point sur l'eau) ; `teleport_player` + `Dust` ; « You go back. » ; aucune tuile : « That spot is blocked. » (`back` inchangé). Deux `/back` de suite font l'aller-retour |
| `/release` | animal sur la tuile visée (`pos.step(facing)`, `animal_at`) apprivoisé par soi : `tamed_by = None`, `staying = false`, « The X is free now. » (nom si présent, puis `name = None`) ; sinon « Face one of your animals. » |
| `/pets` | animaux de `game.animals()` avec `tamed_by` = nom du joueur ; une ligne Info par animal, triées : « The dog — here » (distance < 2) ou « The cat — 30 tiles E, stays » (distance et `compass` comme `/who`, « , stays » si `staying`) ; aucun : « You have no animals. » |
| `/name <nom>` | même ciblage que `/release` ; sans argument : « Usage: /name <name> » ; `clean_name` (16 caractères max), `Animal.name = Some(nom)`, effet `Heart`, « The dog is now called Rex. » (ancien `Animal::label`) |
| `/sign <texte>` | `clean_chat` d'abord : texte vide, sinon « Usage: /sign <text> » ; tuile visée (`pos.step(facing)`) pas un `Sign` : « Face a sign. » ; sinon `World::set_sign` (tronqué à `MAX_SIGN` = 120, plus court que `MAX_CHAT` = 240), effet `Dust`, « You write on the sign. » |
| `/throw <objet>` | un seul mot, sinon « Usage: /throw <item> » ; objet cherché par `parse_item` (partagé avec `parse_item_count`), inconnu : « Unknown item X. » ; sac sans cet objet : « You don't have 1 X. », `throw_item` inchangé ; sinon `Player.throw_item = objet` puis `Game::throw` dans la direction du joueur (voir « Lancer » ; pendant le cooldown, l'objet est choisi mais rien ne part) |
| `/cook <plat>` | plus ou moins d'un mot : « Usage: … » ; objet inconnu : « Unknown item … » ; tuile regardée autre que `Campfire` : « Face a campfire to cook. » ; sans recette : « You can't cook wheat. » ; ingrédients manquants : « You need 2 wheat. » ; sinon `Game::make` (station `CAMPFIRE`) |
| `/craft <item>` | même fonction que `/cook` (`make_at`), station `WORKBENCH` : « Face a workbench to craft. », « You can't craft bread. », « You need 2 wood and 3 stone. », « You craft 1 axe. » |
| `/trade <item>` | même fonction que `/cook` (`make_at`), station `STALL` (table `TRADES`) : « Face a stall to trade. », « You can't trade wood. », « You need 3 bread. », « You trade for 1 iron. » |
| `/eat [objet]` | plus d'un mot : « Usage: /eat [item] » ; avec objet : `parse_item`, puis `ItemDef.heal == 0` : « You can't eat X. » ; sans objet : l'aliment du sac au plus grand `heal`, aucun : « You have nothing to eat. » ; `hp >= MAX_HP` : « You are not hungry. » ; sac sans l'objet : « You don't have 1 X. » ; sinon `remove_items`, `hp` augmente de `heal` (plafonné à `MAX_HP`), `send_inventory`, `send_health`, « You eat the X (+N health). » (N = gain réel) |
| `/give <objet> [n]` | objet = `Item::ALL` par `def().name` (casse ASCII ignorée), `n` : `u16 >= 1`, défaut 1 ; sinon « Usage: /give <item> [n] » ; objet inconnu : « Unknown item X. » ; receveur = autre joueur sur `pos.step(facing)`, sinon autre joueur sur la tuile du donneur (les joueurs se traversent), jamais le donneur ; aucun : « Face a player. » ; moins de n dans le sac du donneur : « You don't have N X. » ; pile du receveur + n > `MAX_STACK` : « <nom>'s bag is full. » (rien n'est retiré avant ces deux tests) ; puis `send_inventory` aux deux et un message à chacun |
| `/put <objet> [n]` | même parsing que `/give` (`parse_item_count`, partagé avec `take`) ; tuile visée pas un `Chest` : « Face a chest. » ; moins de n dans le sac : « You don't have N X. » ; pile du coffre + n > `MAX_STACK` : « The chest is full of X. » (rien n'est retiré) ; sinon `remove_items` sur le sac, `World::chest_mut`, `send_inventory`, « You put N X in the chest. » |
| `/take <objet> [n]` | même parsing et même cible ; coffre avec moins de n (ou sans entrée) : « The chest doesn't have N X. » ; pile du sac + n > `MAX_STACK` : « Your bag is full of X. » ; sinon `remove_items` sur le contenu du coffre (retire les piles à 0), ajout au sac, `send_inventory`, « You take N X from the chest. » |

Commande inconnue : `Unknown command /x, try /help.` ; arguments manquants : `Usage: <usage>`. Ajouter une commande : une entrée dans `COMMANDS` (`name`, `usage`, `help`, `run`) et sa fonction dans `src/commands.rs`.

### Console de l'hôte (stdin)

`run` lance `read_console` : un thread `std` détaché lit `std::io::stdin()` ligne par ligne et pousse `Event::Console(ligne)` dans le même canal d'événements que les connexions. Fin de l'entrée ou erreur (docker sans tty) : le thread s'arrête sans log. Pas `tokio::io::stdin()` : sa lecture bloquante ne s'annule pas et ferait attendre l'arrêt du runtime (Ctrl-C, fin des tests) jusqu'au prochain Entrée ; le thread détaché meurt avec le processus. Dans docker, `stdin_open` et `tty` du service `server` permettent `docker attach` (détacher : Ctrl-P Ctrl-Q).

`run` intercepte `Event::Console` : `commands::console(game, ligne)` traite la ligne et renvoie `true` pour `/save`, auquel cas `run` appelle `save_in_background(.., manual = true)` (même écriture asynchrone que l'autosave, mais sans toucher au compteur ni à la rotation des backups ; journal « world saved »). Passer par `Game::event` ignore `/save` (pas d'accès disque dans `Game`). Table à part de `COMMANDS` : jamais accessible aux joueurs. Le `/` initial est optionnel, le nom de commande insensible à la casse, la ligne vide ignorée ; commande inconnue : `warn` « unknown console command /x, try /save /say /msg /list /kick /weather /time /give /tp ». Les réponses vont dans le journal du serveur (`tracing`), pas aux joueurs.

| Commande | Effet |
|---|---|
| `/save` | sauvegarde immédiate (sans rotation) ; « world is not persisted » si pas de dossier de monde ; ignorée (warn « previous save still writing, skipped ») si une écriture est en cours |
| `/say <texte>` | `LogKind::System` à tous : `[host] <texte>` ; texte nettoyé comme le chat (`clean_chat`) |
| `/msg <nom> <texte>` | `LogKind::System` au seul joueur : `[host] (private) <texte>` ; nom en ligne par `longest_name_prefix` (espaces possibles, casse ASCII ignorée), texte `clean_chat` ; nom introuvable : `warn` « no player named … online », texte vide : `warn` usage ; succès : `info` « sent to <nom> » |
| `/list` | une ligne `info` par joueur en ligne, triée : `nom x,y` ; « no player online » |
| `/kick <nom>` | nom = tout l'argument, casse ASCII ignorée (comme `/tp`) ; `Rejected("kicked by host")` puis `Game::leave` (la chute du `tx` ferme la connexion, le joueur passe dans `offline`) ; inconnu : `warn` « no player named X online » |
| `/tp <nom> <x> <y>` | analyse depuis la droite (`y`, puis `x`, en `i32`), reste = nom (espaces permis, casse ASCII ignorée) ; `x` ou `y` au-delà de `MAX_COORD` (1000000) en valeur absolue : `warn` « x and y must be between -1000000 and 1000000 », joueur non déplacé ; cible si `ai::free`, sinon `free_spot_near`, sinon `warn` « spot x,y is blocked » ; `teleport_player` (alimente `/back`) + `Dust`, le joueur reçoit (System) « [host] teleported you to x, y. » ; erreurs : `warn` « usage: /tp <name> <x> <y> », « no player named X online » |
| `/weather` | `Game::skip_weather` met `next_weather` à maintenant : le prochain `tick` bascule `raining`, diffuse `ServerMsg::Weather` et annonce « It starts raining. » / « The rain stops. », puis tire la durée de l'épisode suivant ; `info` « weather will change on next tick » |
| `/time day\|night` | `Game::set_hour(7)` ou `set_hour(21)` : règle `Game.time_offset_ms` (non sauvegardé, 0 au démarrage) pour que `day_ms(maintenant)` vaille `heure * day_len / 24`, puis diffuse `ServerMsg::Time` tout de suite ; `info` « time set to 07:00 » / « time set to 21:00 », autre argument : `warn` « usage: /time day\|night » |
| `/give <nom> <objet> [n]` | analyse depuis la droite (nom avec espaces possible) : dernier mot lu en `i64` (`parse_give_count` : des chiffres qui débordent `i64` sont saturés, signe compris) : entier ≥ 1 = `n` (ramené à `u32`, saturé), entier ≤ 0 = `warn` « n must be at least 1 » sans rien donner, pas un entier = fait partie du nom d'objet et `n` = 1 ; objet par `def().name`, casse ignorée, joueur par nom (casse ASCII ignorée) ; si `count_of + n > MAX_STACK` : `warn` « X's bag is full », rien donné ; sinon `add_items`, `send_inventory`, log « The host gives you n objet. » au joueur et `info` « gave n objet to X » ; erreurs : `warn` « usage: /give <name> <item> [n] », « unknown item X », « no player named X online » |

### Animaux et index de tuiles

`Game.animals` (`HashMap<EntityId, Animal>`) est accompagné de `animal_index` (`HashMap<Pos, EntityId>`) : `animal_at(pos)` est O(1) (il servait de scan linéaire, appelé par `ai::free` jusqu'à 3 fois par pas, `Build`, `Interact`). Les deux champs sont privés à `game.rs` et `Animal.pos` aussi (lecture par `Animal::pos()`, liste par `Game::animals()`, modification des autres champs par `Game::animal_mut`). Seuls points de mutation :

- `Game::insert_animal(espèce, pos, maître, staying, now)` : crée l'animal (spawn de chunk, chargement de save, naissance par `ai::breed`, rôdeur par `Game::spawn_prowler`). `Animal.hp` vient de `Ai.hp` (non sauvegardé : un adversaire entamé retrouve ses PV au redémarrage). Un animal par tuile : si la tuile est déjà prise, rien n'est créé (`None`) ; le générateur et `ai::free` l'évitent, mais une vieille save ou un animal arrivé dans un chunk pas encore peuplé peuvent le provoquer (l'animal en trop est ignoré).
- `Game::move_animal(id, pos)` : pas, sidestep, téléportation (`ai::try_step`, `ai::teleport_near`). L'appelant a vérifié que la tuile est libre.
- `Game::remove_animal(id)` : retire l'animal de `animals` et de `animal_index` ensemble (rôdeurs au matin). Les clients suivent avec le `ServerMsg::Entities` du tick.

Tout retrait d'animal (mort, despawn) passe par `remove_animal`. En test, `Game::assert_animal_index` compare l'index à un recalcul complet.

### Sessions et déconnexions

`Game.players` est indexé par `ConnId` (unique par connexion TCP). La tâche connexion (`crates/server/src/net.rs`) :

- ferme la session après `READ_TIMEOUT` = 15 s sans message du client (le client envoie un `Ping` toutes les 5 s) ; une coupure sans fermeture TCP (wifi, half-open) n'immobilise donc plus une session fantôme pendant ~15 min ;
- arrête la lecture quand la tâche d'écriture se termine (écriture en échec, ou `Game` qui lâche le `tx`), et abandonne l'écriture à la fin de la lecture ;
- envoie `Event::Leave(conn)` à la fin.

Côté `Game` :

- Envoi par `Player::send` (`try_send`). File pleine : drapeau `overflow`, déconnexion au tick suivant. File fermée : rien, le `Leave` de la tâche réseau arrive de lui-même.
- `join` avec un nom déjà connecté **remplace** la session : l'ancien joueur est retiré de `players` (son `tx` est lâché, ce qui ferme sa connexion), il reçoit `Rejected("name <nom> used by a new connection")` en dernier message, et la nouvelle connexion reprend `id`, position, orientation, inventaire, PV et home (journal système « <nom> reconnected. » au lieu de « joined the world. »). Pas de passage par `offline`. Un nom qui ne diffère d'un joueur en ligne que par la casse ASCII (`Bob` vs `bob`) est le même personnage : la session est remplacée sous le nom en ligne. Exception, un monde ancien qui a les deux personnages : si le nom demandé existe exactement dans `offline`, la nouvelle connexion reçoit `Rejected("name <autre> is already online")` et n'est pas insérée. Hors ligne, de même, un nom absent de `offline` mais égal à une clé à la casse ASCII près devient cette clé (la plus récemment partie s'il y en a plusieurs ; la clé exacte gagne toujours) : le joueur reprend son personnage, ses animaux et son courrier sous son nom d'origine, annoncé par `Welcome`. Les animaux apprivoisés sont liés au nom : rien à migrer.
- Message d'accueil : `Options.motd` (`--motd`, `IDK_MOTD`) est nettoyé une fois dans `load` (`game::clean_chat` : caractères cachés retirés, `MAX_CHAT`, vide → `None`) et rangé dans `Game.motd` (non sauvegardé) ; `join` l'envoie au joueur (`tell`, `LogKind::System`) juste après « joined the world. » / « reconnected. », remplacement de session compris, avant le courrier.
- Fin de `join` : si `Game.mail` contient des messages pour ce nom (clé exacte, la même que `offline`), ils sont remis (« While you were away: » puis un `Chat { from: "<exp> -> <nom>" }` par message), `last_msg_from` = dernier expéditeur (pour `/r`), et l'entrée est retirée.
- Le `Leave` tardif de l'ancienne `ConnId` ne trouve plus de joueur : sans effet, il n'écrase ni le nouveau joueur ni `offline`.
- Nom nettoyé par `clean_name` (shared) (contrôles et caractères de format Unicode invisibles filtrés via `is_hidden_char`, `trim`, 16 caractères) ; plus de suffixe numérique.

## Monde par chunks

`World` (`crates/server/src/world/mod.rs`) génère les chunks à la demande et les garde en mémoire (aucune éviction : aucun `remove` ni `retain` sur `chunks` dans le code).

```mermaid
flowchart TD
    A["World::chunk(cp)"] --> B{"en mémoire ?"}
    B -- oui --> R["Chunk existant"]
    B -- non --> G["Generator::generate(cp)"]
    G --> S{"cp dans spawned ?"}
    S -- non --> P["spawns -> pending_spawns"]
    S -- oui --> E["pending_spawns vide"]
    P --> R
    E --> R
    R --> L["World::load(cp)"]
    L --> F{"première fois pour cp ?"}
    F -- oui --> T["insère cp dans spawned, remplit le coffre et le panneau de ruine, vide pending_spawns"]
    T --> Gm["Game crée les Animal"]
    F -- non --> N["aucun animal, coffre inchangé"]
```

- **Génération** (`generator.rs`) : déterministe pour une graine donnée. L'altitude vient de `fbm(seed, x, y, 160.0, 5)`, la température et l'humidité de deux autres champs de bruit ; `Biome::select(altitude, température, humidité)` choisit le biome parmi la table `BIOMES` (bande d'altitude, puis climat le plus proche). La tuile est tirée dans la palette pondérée du biome, par hachage de la position.
- **Ruines** : `Generator::ruin(cp)` renvoie le coin nord-ouest d'une ruine de 7×7 cases, ou `None`. `hash2(seed ^ 0x2019, cp.x, cp.y)` décide la présence (1 chunk sur `RUIN_ODDS` = 20) et la position (la ruine tient dans le chunk). Aucune ruine si l'un des 4 coins ou le centre est dans `NO_RUIN_BIOMES` (`DeepLake`, `Lake`, `Shore`, `Mountain`, `Peak`). `generate` pose le dessin `RUIN` (`.` = terrain inchangé) avant le tirage des animaux, sans consommer le RNG, et renvoie le coin dans `Generated.ruin`, gardé dans `Chunk.ruin` (aussi pour les chunks restaurés). La ruine vient de la génération : le chunk n'est pas `modified`. Après le tirage des animaux, et sans consommer le RNG, `generate` ajoute aux `spawns` un `Species::Guardian` en `coin + (3, 3)` : seules les ruines jamais chargées (hors `spawned`) en reçoivent un, et un gardien détruit ne revient pas.
- **Comptoirs** : `Generator::outpost(cp)`, comme `ruin` (tirage commun `site` : position, 4 coins et centre hors `NO_RUIN_BIOMES`) avec `hash2(seed ^ 0x7ADE, cp.x, cp.y)`, 1 chunk sur `OUTPOST_ODDS` = 60, `None` si le chunk a une ruine. `generate` pose le dessin `OUTPOST` (5×5, étal en `outpost_stall(coin)`) avec la même fonction `draw` que les ruines, sans consommer le RNG. `Tile::Stall` : obstacle incassable, sans coût, `light: 5`. Rien n'est sauvegardé ni posé au `load`. Un chunk modifié avant les comptoirs garde ses tuiles, sans comptoir.
- **Butin des ruines** : à la première `load` du chunk, si la case du coffre (`ruin_chest(coin)`) est toujours un `Chest`, `chests` reçoit `ruin_loot(cp)` (3 lignes différentes de `LOOT`, tirées d'un `Rng` dérivé du même hachage), sans écraser un contenu existant. Un coffre vidé reste vide : `cp` est dans `spawned`, sauvegardé. Monde antérieur aux ruines : un chunk déjà dans `spawned` a le terrain de la ruine et un coffre vide et un panneau vierge ; un chunk modifié garde ses tuiles, sans ruine.
- **Apparitions** : à la génération, on tire les animaux selon `spawns` du biome central du chunk (moyenne par espèce, partie entière plus tirage de la partie fractionnaire). Ils attendent dans `pending_spawns`.
- **Panneau des ruines** : au même moment, si la case du panneau (`ruin_sign(coin)`) est toujours un `Sign` sans texte, `signs` reçoit « Another ruin lies {dist} tiles {dir}. » vers le coffre de `next_ruin(panneau)` : ruine la plus proche (`Pos::dist`) à `NEXT_RUIN_CHUNKS` = 12 chunks ou moins, dont le chunk n'est pas dans `spawned`. Aucune : « Nothing but wind beyond these walls. ». Le texte reçoit en plus « Traders camp {dist} tiles {dir}. » vers l'étal de `nearest_outpost(panneau)` : même portée, chunk chargé ou non (calcul commun `nearest`). Texte figé, sauvegardé avec les panneaux, chunk non modifié.
- **`load(cp)`** : remplit le coffre et le panneau de ruine et renvoie les animaux une seule fois (première insertion dans `spawned`). Lire une tuile avant n'efface pas les animaux (test `reading_a_tile_does_not_lose_the_chunk_animals`).
- **`spawned`** : ensemble des chunks déjà chargés une fois (animaux créés, coffre et panneau de ruine remplis). Il survit aux redémarrages et évite les doublons : un chunk régénéré après redémarrage n'a plus de `pending_spawns`.
- **`signs`** : `HashMap<Pos, String>`, texte des panneaux (`sign`, `set_sign` tronqué à `MAX_SIGN` = 120 caractères, `signs()`). `set_tile` supprime l'entrée dès que la nouvelle tuile n'est pas `Tile::Sign`. Sauvegardé dans `SaveData.signs`, réinjecté par `from_save` (pas par `World::restore`).
- **`chests`** : `HashMap<Pos, Inventory>`, contenu des coffres (`chest`, `chest_mut` crée l'entrée vide, l'appelant garantit `Tile::Chest`, `chests()`). `set_tile` supprime l'entrée dès que la nouvelle tuile n'est pas `Tile::Chest`. Sauvegardé dans `SaveData.chests` (coffres non vides), réinjecté par `from_save`. `break_tile` refuse de casser un coffre non vide (« The chest is not empty. »).
- **`modified`** : un chunk dont une tuile a changé (`set_tile`) est sauvegardé en entier ; les autres sont régénérés au chargement.
- **Point d'apparition** (`spawn_point`) : anneaux carrés autour de (0, 0), échantillonnés toutes les 8 tuiles, d'abord dans `Plains` ou `Meadow`, sinon un biome dont l'altitude minimale est ≥ `LAND_MIN` (-0,3, donc hors `shore`), sur une tuile praticable, hors du carré d'une ruine ou d'un comptoir (`in_building`). Calculé une fois (`OnceCell`).
- **Connexion** (`Game::join`, `crates/server/src/game.rs`) : la position de départ (sauvegardée si le joueur était hors ligne, sinon `spawn_point`) est lue dans le monde modifié. Si la tuile n'est plus praticable (mur posé entre-temps), `nearest_walkable` prend la tuile praticable la plus proche (anneaux carrés, rayon max 32). `build` ne protège donc que les joueurs en ligne.

### Streaming de chunks

`Game::stream_chunks(conn)` : pour chaque chunk dans le rayon `VIEW_CHUNKS` (3, `crates/shared/src/protocol.rs`) autour du joueur non présent dans `Player.sent`, appelle `world.load`, crée les animaux fraîchement apparus (`place_spawned_animal` : la tuile prévue si elle est libre (`ai::free` : praticable, sans animal ni joueur, donc un animal neuf n'apparaît jamais sous un joueur), sinon la première tuile libre dans un rayon de 2 (`SPAWN_SLIDE`), sinon l'animal est perdu), envoie `ServerMsg::Chunk` et l'ajoute à `sent`. Les chunks à plus de `KEEP_CHUNKS` (= `VIEW_CHUNKS + 1`, partagé avec le client) sont retirés de `sent` ; le client les oublie à la même distance, ils seront renvoyés au retour.

> [!NOTE]
> Seuls les rôdeurs sans maître disparaissent (au matin, voir « Tick »). Les autres animaux sont simplement gelés quand aucun joueur n'est à moins de `ACTIVE_RADIUS` tuiles (= `VIEW_TILES`, soit environ 2 fois la largeur et 6 fois la hauteur affichées par un terminal 120×40), sauf un animal apprivoisé dont le maître est en ligne (toujours actif, il est téléporté près de lui).

## IA des animaux (paramétrique)

`crates/server/src/ai.rs` : une routine unique, pilotée par la struct `Ai` de chaque espèce (`crates/shared/src/content/species.rs`). Ajouter un animal n'ajoute pas de code : voir [guide-ajout-contenu.md](../guide-ajout-contenu.md).

| Champ `Ai` | Effet |
|---|---|
| `step_ms` | délai entre deux pas (jitter de plus ou moins 25 %) |
| `idle` | probabilité de rester immobile (animal sauvage : au moins 0,95 la nuit) |
| `flee_radius` | fuit les joueurs plus proches que cette distance (0 = ne fuit jamais, même avec un joueur sur sa tuile) ; ignore les joueurs qui ont `food` de l'espèce dans leur inventaire (`threat` dans `act` : sinon impossible à nourrir) |
| `curious_radius` | s'approche des joueurs plus proches, une fois sur deux (arrêt à `FOLLOW_DIST` = 2 ; 0 = indifférent) |
| `tameable` | une caresse le fait suivre le joueur ; une nouvelle caresse du maître bascule suit / reste (`Animal.staying`, sauvegardé) ; `/release` le libère ; caressé par un autre joueur, il change de maître (et suit) si le maître est hors ligne depuis `TAME_EXPIRY_SECS` (7 jours réels) ou inconnu, sinon « loyal to » |
| `tame_fed` | apprivoisable seulement pendant qu'il est nourri (`fed_until` dans le futur, par `e` ou par un aliment lancé) : la caresse le fait alors suivre comme `tameable`. Une fois apprivoisé, la bascule suit / reste ne demande plus de repas (`pet` laisse passer tout animal qui a un maître). Vrai pour le loup |
| `sound_chance` | probabilité par pas d'émettre un son |
| `swims` | peut entrer sur l'eau peu profonde (`Tile::Water`, jamais `DeepWater`) : `try_step` accepte la tuile si `free` ou si (`swims`, eau, sans animal ni joueur). `free` (apparitions, `/tp`, `/home`, `/spawn`, `/back`, chemin du loup) et `teleport_near` restent inchangés |
| `grazes` | broute : à la fin de `act`, après le déplacement (ou sans bouger), un animal sans maître (`tamed_by` vide) sur `Tile::Wheat`, sans `Tile::Scarecrow` à `SCARECROW_RADIUS` = 5 tuiles ou moins (`Game::any_tile_within`), la remplace par `Tile::Sprout` (`set_tile`), planifie la repousse (`schedule_regrow`) et logue « The cow eats the wheat. » à `HEAR_RADIUS`. Vrai pour vache, mouton, chèvre, lapin, poule. Un animal gelé (hors `ACTIVE_RADIUS`) ne broute pas |
| `hunt_radius`, `bite` | chasse : la nuit (à toute heure avec `hp > 0`, voir la ligne `hp`), un animal sans maître, ni effrayé ni éclairé vise le joueur le plus proche à `hunt_radius` ou moins, ni couché, ni absent, sans objet à `ItemDef.light` > 0 dans son sac (`Lantern`) et dans le noir (`prey`, `Game::is_lit`). Il avance vers lui par un plus court chemin (`path_dir` : parcours en largeur sur les cases `free`, non éclairées et à `hunt_radius` ou moins de l'animal ; sans chemin, il ne bouge pas), sans jamais entrer sur une tuile éclairée ; au contact (tuile voisine en ligne droite ou même tuile) si le sac de la proie contient `food`, il en retire 1 (`remove_items`, `send_inventory`, journal Info « The wolf snatches a fish from your bag and runs off. ») sans morsure et détale (`scared_until = now + SNATCH_CALM` = 30 s) ; sinon il appelle `Game::hurt` et attend `BITE_DELAY_MS` = 1500 ms. 0 = ne chasse pas. Un chasseur sauvage nourri (`eating` dans `act`) reste immobile : ni chasse, ni vol, ni fuite, même effrayé ; un vol d'aliment ne le nourrit pas. Loup : 16 et 2 ; gardien : 8 et 3 |
| `guards` | garde : après son déplacement (ou sans bouger, donc aussi en `staying`), un animal dont le maître est en ligne effraie (`scared_until` = `now + SCARED_FOR`) les animaux sauvages à `hunt_radius` > 0, à `GUARD_RADIUS` = 5 tuiles ou moins et pas déjà effrayés (`guard`), sauf les adversaires (`hp > 0`) ; effet `Sound` et « The dog barks at the wolf. » à `HEAR_RADIUS`, une fois par effroi. Vrai pour le chien et le loup (un animal `guards` n'effraie que les animaux sans maître) |
| `hp` | points de vie d'un adversaire destructible (0 = animal). Seul marqueur d'un adversaire, sans test sur l'espèce. Il chasse de jour comme de nuit, sans rester dans le noir (`prey`, `path_dir` et `try_step` ignorent lumière et lanterne ; joueur couché ou absent toujours ignoré), frappe (« The guardian strikes you! » au lieu de « bites you! »), n'est pas effrayé par `guard`, et les objets lancés le détruisent (voir « Lancer »). Gardien de pierre (`Species::Guardian`, `idle` 1,0 : immobile sans proie) : 16 |

`ai::step` calcule la liste des joueurs une fois par tick, puis filtre les animaux : `next_step` échu d'abord, puis actif si le maître est en ligne (quelle que soit la distance, sinon la téléportation de `act` ne serait jamais atteinte) ou si un joueur est à moins de `ACTIVE_RADIUS`. Le déchargement de chunks est côté client uniquement : les animaux vivent dans `Game.animals`, rien à décharger côté serveur.

Priorité de décision dans `act` : animal `staying` ne bouge pas du tout (ni errance ni téléportation, même maître loin ou hors ligne) ; animal apprivoisé trop loin (plus de `TELEPORT_DIST` = 40) se téléporte à côté de son maître ; apprivoisé au-delà de `FOLLOW_DIST` suit son maître (délai entre pas divisé par deux, plafonné à 200 ms) ; apprivoisé proche flâne (idle 0,85) ; apprivoisé dont le maître est hors ligne flâne aussi (idle 0,85), sans fuite ni curiosité envers les autres joueurs, et reste à lui (`tamed_by`) ; sinon, chasseur sauvage (`hunt_radius` > 0) nourri : immobile ; sinon, animal sauvage effrayé (`scared_until > now`, non sauvegardé, posé par un projectile qui blesse, un chien gardien ou un vol d'aliment) : il s'éloigne du joueur le plus proche, qu'il porte ou non son aliment, à `ai.step_ms / 2`, direction au hasard si `dir_to` ne donne rien ; sinon chasse (`hunt_radius` ; la nuit, ou à toute heure avec `hp > 0`) ; sinon fuite, attrait (animal sauvage : pas vers le joueur le plus proche qui porte `def.food`, s'il est à `LURE_RADIUS` (6) tuiles ou moins et au-delà de `FOLLOW_DIST`, sans tirage aléatoire, à `ai.step_ms`, de jour comme de nuit), curiosité, puis errance ; la nuit (19:00 à 05:00, `Game::is_night`, calculé une fois par `step`), l'errance de l'animal sauvage reste immobile au moins `SLEEP_IDLE` (0,95) du temps (`wander_idle`), fuite et curiosité restent actives. Un pas bloqué tente un déplacement latéral, jamais le demi-tour. Les sons passent dans le journal des joueurs à moins de `HEAR_RADIUS` (10) tuiles, avec un effet `Sound`.

### Nourrir et reproduction

`ai::pet` (appelée par `Game::interact` avec `now`) teste d'abord le repas : si `Animal::can_eat` (pas nourri, `Animal.fed_until` vide ou passé, et `now >= Animal.next_breed`) si l'espèce a un `SpeciesDef.food` (`None` : elle ne mange rien) et si `remove_items` en retire 1 du sac du joueur, alors `fed_until = now + FED_FOR` (60 s), `send_inventory`, effet `Heart`, journal Info « The cow eats the flower. », et retour : pas de caresse, donc pas de bascule suit / reste. Sinon la caresse habituelle s'applique. Un aliment lancé sur l'animal le nourrit aussi, à distance (voir « Actions des joueurs », « Lancer »). Le repas passe avant la règle de maître : on peut nourrir l'animal apprivoisé d'un autre joueur (le refus « loyal to » ne concerne que l'apprivoisement).

`ai::breed`, appelée en fin de `ai::step` (donc à chaque tick), ne regarde que les animaux nourris (`fed_until > now`) sans `hunt_radius` (deux loups nourris ne font pas de louveteau, qui naîtrait sauvage et mordrait), triés par id (déterministe). Pour un animal, la première autre bête non appariée de même espèce à `BREED_RANGE` (3) tuiles ou moins est son partenaire. Si le chunk du premier parent compte moins de `MAX_ANIMALS_PER_CHUNK` (8) animaux et si `free_spot_near` donne une tuile, `insert_animal` crée le petit (sauvage, `None, false`), effet `Heart` ; les deux parents repassent à `fed_until = None` et `next_breed = now + BREED_COOLDOWN` (300 s). Plafond atteint ou aucune tuile libre : rien ne naît, les parents restent nourris jusqu'à l'expiration. Un animal fait au plus une paire par tick.

`fed_until` et `next_breed` ne sont pas sauvegardés (aucune migration) : `insert_animal` les initialise à `None` et `now`, donc après un redémarrage tout animal est non nourri et sans délai.

## Sauvegarde

`crates/server/src/save.rs` : un seul fichier postcard, `<world>/world.bin`, écrit via `world.bin.tmp` (fsync) puis `rename` (atomique) et fsync du dossier : une coupure de courant laisse l'ancien ou le nouveau fichier, jamais un fichier tronqué.

| Champ de `SaveData` | Contenu |
|---|---|
| `version` | `SAVE_VERSION` (8) ; lue seule en tête de fichier ; version inconnue (ex. future) : erreur « unsupported save version N » |
| `seed`, `next_id` | graine du monde, prochain identifiant d'entité |
| `players` | `SavedPlayer { name, pos, facing, inventory, home, last_seen }` (`home: Option<Pos>`, `/sethome` ; `last_seen` : secondes Unix, l'ordre des champs est le format) des joueurs connectés et hors ligne ; à la reconnexion sous le même nom, le joueur reprend sa position, son inventaire et son home (`Game.offline`, qui stocke aussi `last_seen`). `last_seen` est posé à `leave` (`game::unix_now`) ; à la sauvegarde, un joueur en ligne prend l'heure courante, un hors ligne garde la valeur stockée |
| `chunks` | chunks modifiés uniquement |
| `spawned` | chunks déjà chargés une fois (animaux créés, coffre et panneau de ruine remplis) |
| `animals` | `(espèce, position, maître, staying, nom)` (`SavedAnimal`) ; de nouveaux identifiants sont attribués au chargement ; deux animaux sur la même tuile : le second est ignoré (avertissement) |
| `signs` | `(position, texte)` des panneaux (ajouté en v6) ; au chargement (`from_save`, après `World::restore`, via `set_sign`), un texte sur une tuile qui n'est pas un `Sign` est ignoré |
| `chests` | `(position, contenu)` des coffres non vides (`Inventory`, dernier champ, ajouté en v7) ; `to_save` ignore les coffres vides ; au chargement (`from_save`, via `chest_mut`), un contenu sur une tuile qui n'est pas un `Chest` est ignoré |
| `mail` | `(destinataire, [(expéditeur, texte)])` : `Game.mail`, messages `/msg` en attente pour les joueurs hors ligne, ordre d'envoi conservé (dernier champ, ajouté en v8) ; `to_save` trie par destinataire (fichier déterministe) ; au chargement, une boîte dont le destinataire n'est pas dans `offline` est ignorée et une boîte de plus de `MAX_MAIL` est tronquée aux premiers |

Déclencheurs (`crates/server/src/lib.rs`) : toutes les 60 s (`AUTOSAVE`), `/save` sur la console de l'hôte, et à l'arrêt sur ctrl-c, SIGTERM ou SIGHUP (fenêtre du terminal fermée ; `shutdown_signal` dans `main.rs`). `log_internal_errors(false)` évite que `tracing` panique quand le terminal a disparu. Une erreur d'écriture est journalisée sans arrêter le serveur.

- **Autosave asynchrone** : `game.to_save()` (clone, rapide) est pris dans la boucle de jeu, puis `save::write` (fsync) part dans `tokio::task::spawn_blocking` : les ticks ne sont plus bloqués par le disque. `run()` garde le `JoinHandle` ; si l'écriture précédente tourne encore (`!is_finished()`), l'autosave (ou le `/save`) est ignoré (« previous save still writing, skipped »), jamais deux écritures en parallèle.
- **Sauvegarde finale** : synchrone, après avoir attendu (`await`) l'éventuelle écriture d'autosave en cours, pour ne jamais écrire deux fois en même temps dans `world.bin.tmp`. Au démarrage : sauvegarde existante (graine ignorée) sinon nouveau monde avec `--seed` ou une graine tirée de l'horloge.

- **Copies tournantes** : `save::rotate_backups(dir, keep)` supprime `world.bin.<keep>`, décale `world.bin.<i>` vers `.<i+1>` (i décroissant) puis **copie** `world.bin` vers `world.bin.1` (l'original reste). `keep` = `Options.backups` (`--backups`, env `IDK_BACKUPS`, défaut 3 ; 0 = aucune, `world.bin` absent = rien). Appelée une fois au démarrage après un `save::read` réussi, puis par la tâche `spawn_blocking` de l'autosave tous les `BACKUP_EVERY` (10) autosaves (10 min), **avant** `save::write` (même thread). Pas de rotation à l'arrêt. Échec de rotation : `warn`, sans bloquer. Save illisible : l'erreur (chemin inclus) est suivie de « backups: world.bin.1..N in <dir> » si `world.bin.1` existe. Restauration manuelle uniquement.

Chargement : `save::decode` lit d'abord `version` seule (`postcard::take_from_bytes::<u32>`, premier champ de `SaveData`, varint), puis dispatche par `match`. Huit bras : `SAVE_VERSION` (8) décode `SaveData` ; `7` décode `v7::SaveData` (copie figée, sans courrier) puis la convertit (`From`, `mail` vide) ; `6` décode `v6::SaveData` (copie figée, sans coffres) puis la convertit (`From`, `chests` vide) ; `5` décode `v5::SaveData` (copie figée, avec ses propres `SavedPlayer` et `SavedAnimal`, sans panneaux) puis la convertit (`From`, `signs` vide) ; `4` décode `v4::SaveData` (copie figée, avec sa propre `SavedPlayer`, animaux sans nom) puis la convertit (`From`, noms à `None`) ; `3` décode `v3::SaveData` (copie figée, sans `last_seen` ni `staying`) puis la convertit (`From`, `last_seen` = heure du chargement, `staying = false`) ; `2` décode `v2::SaveData` (copie figée, sans home) puis la convertit (`From`, homes à `None`, plus les valeurs par défaut de la v3 et de la v4) ; `1` décode `v1::SaveData` (copie figée, sans inventaire ni home) puis la convertit (`From`, inventaires vides, homes à `None`, plus les valeurs par défaut de la v3 et de la v4). `validate` s'applique ensuite à tous.

Validation au chargement (`save::validate`, appelée par `decode`) : chaque chunk de `chunks` doit avoir exactement `CHUNK_AREA` tuiles, sinon erreur « invalid chunk at (x, y) » (sinon panic d'index au premier accès). Un id de tuile inconnu est refusé par le décodage postcard (variante d'enum invalide). Le chargement renvoie donc `Err` (le serveur ne démarre pas) au lieu de paniquer plus tard. `save::read` préfixe toute erreur de décodage ou de validation par le chemin du fichier (`<world>/world.bin: ...`) ; le fichier n'est jamais écrasé.

> [!WARNING]
> Un changement incompatible du format doit ajouter une version (`version` doit rester le premier champ) :
> 1. copier la struct `SaveData` actuelle, figée, dans un module `save::v<N>` (N = ancienne version) ;
> 2. incrémenter `SAVE_VERSION` puis modifier `SaveData` ;
> 3. ajouter dans `decode` le bras `N =>` : décoder `v<N>::SaveData` puis convertir vers `SaveData`.

## Docs liées

- [carto-protocole.md](../carto-protocole.md)
- [guide-ajout-contenu.md](../guide-ajout-contenu.md)
- [client/carto-architecture.md](../client/carto-architecture.md)
