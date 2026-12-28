# console-rust-game-idk

Jeu multijoueur temps réel dans le terminal, en Rust. Monde ouvert infini généré procéduralement, animaux, mode incognito, rendu ASCII façon roguelike.
Serveur faisant autorité, client TUI (ratatui). Pensé pour être joué entre amis en LAN.

## Jouer en solo (docker)

```sh
docker compose run --rm client
```

Construit les images, démarre aussi le serveur, puis lance le client. Nom de joueur : `IDK_NAME=Bob docker compose run --rm client`.

### Mettre à jour

```sh
git pull
docker compose --profile client build
```

`run` ne construit une image que si elle manque : sans reconstruction, le client garde l'ancienne image et le serveur le rejette (`protocol mismatch`). Le service `client` est dans le profil compose `client` : un `docker compose build` sans `--profile client` ne reconstruit que le serveur. Serveur déjà lancé : `docker compose up -d server` le relance sur la nouvelle image.

## Héberger en LAN

Sur la machine hôte :

```sh
docker compose up -d server          # IDK_SEED=42 pour fixer la graine d'un nouveau monde, IDK_DAY_LENGTH=300 pour un jour de 5 min
```

L'image serveur a un healthcheck (connexion TCP locale) : `docker compose ps` indique `healthy` une fois le serveur prêt, et le client compose attend cet état pour démarrer.

Les joueurs se connectent (port 7777) avec, au choix :

```sh
cargo run --release -p idk-client -- --server <ip>:7777
docker compose run --rm --no-deps -e IDK_SERVER=<ip>:7777 client
```

`--no-deps` évite de démarrer un serveur local inutile sur la machine du joueur.

### Console de l'hôte

Le serveur lit des commandes sur son entrée standard. Avec docker : `docker attach <conteneur>` (nom via `docker compose ps`), détacher avec Ctrl-P puis Ctrl-Q (Ctrl-C arrêterait le serveur). Sans docker : taper dans le terminal du serveur.

| Commande | Effet |
|---|---|
| `/save` | écrit le monde tout de suite |
| `/say <texte>` | message `[host] <texte>` à tous les joueurs |
| `/msg <nom> <texte>` | message privé `[host] (private) <texte>` au joueur en ligne (le nom peut contenir des espaces) |
| `/list` | joueurs en ligne et leur position |
| `/kick <nom>` | déconnecte le joueur (il voit « kicked by host ») |
| `/weather` | bascule la météo tout de suite (pluie ↔ temps clair), annoncée aux joueurs |
| `/time day\|night` | règle l'heure du monde sur 07:00 ou 21:00, envoyée aux joueurs (non sauvegardé) |
| `/give <nom> <objet> [n]` | ajoute `n` (1 par défaut) `objet` au sac du joueur (refusé si la pile dépasse le maximum) ; le joueur est prévenu |
| `/tp <nom> <x> <y>` | téléporte le joueur en (x, y) ou sur une tuile libre voisine (le nom peut contenir des espaces ; x et y entre -1000000 et 1000000) ; il est prévenu, `/back` le ramène |

Le `/` initial est optionnel. Sans terminal (entrée standard fermée), la console s'éteint et le serveur tourne normalement.

## Sans docker

```sh
cargo run --release -p idk-server -- --port 7777 --world ./world
cargo run --release -p idk-client -- --server 127.0.0.1:7777
```

Options serveur : `--bind`, `--port`, `--world`, `--seed`, `--backups`, `--day-length`, `--motd` (env `IDK_BIND`, `IDK_PORT`, `IDK_WORLD`, `IDK_SEED`, `IDK_BACKUPS`, `IDK_DAY_LENGTH`, `IDK_MOTD`). `--day-length` : durée d'un jour du monde en secondes, de 60 à 86400 (défaut 1200, soit 20 min). `--motd "texte"` : message d'accueil affiché dans le journal de chaque joueur à sa connexion (nettoyé comme le chat, 240 caractères max ; en docker : `IDK_MOTD="..." docker compose up -d server`). `--version` (serveur et client) affiche la version du paquet et celle du protocole.
Options client : `--server`, `--name`, `--incognito`, `--configure` (env `IDK_SERVER`, `IDK_NAME`). Avec une config existante, les options de la ligne de commande ne valent que pour la session : elles ne sont pas écrites dans la config. Au premier lancement (ou avec `--configure`), `--server` et `--name` préremplissent l'assistant et sont donc sauvés si tu valides.

## Contrôles

| Touches | Action |
|---|---|
| flèches, `wasd`, `hjkl`, `zqsd` | se déplacer |
| `e`, espace | interagir : saluer un joueur (« You wave at … », il est prévenu) ; caresser un animal, ou le nourrir si son aliment est dans le sac (deux animaux nourris de la même espèce à 3 tuiles ou moins : un petit naît) ; ouvrir / fermer une porte ou un portail ; lire un panneau (son texte s'affiche dans le journal) ; ouvrir un coffre (son contenu s'affiche dans le journal) ; face à un lit : ta position devient ton home (comme `/sethome`, refusé sur l'eau), et la nuit tu te couches (voir « Jour et nuit ») ; relever une nasse ; pêcher face à l'eau (1 chance sur 3, 1 sur 2 sous la pluie, une tentative par seconde au plus ; en eau profonde, 1 prise sur 6 est du fer) ; face à un feu de camp : cuisiner (voir « Agriculture ») ; face à un établi : lire la liste des recettes (voir « Établi ») ; face à un étal : lire la liste des échanges (voir « Comptoirs ») ; face à une ruche : récolter le miel (voir « Agriculture ») |
| `b` | construire la tuile choisie (mur, porte, portail (2 bois), lit (2 bois, 2 fibres)… : voir `[`, `]`) ; buisson nu (1 baie) : planté, il repousse en buisson à baies ; pont (2 bois) : seulement face à l'eau peu profonde, on marche dessus ; nasse (3 bois, 2 fibres) : seulement face à l'eau peu profonde, elle prend 1 poisson toutes les 5 min (voir « Agriculture ») ; dallage (1 pierre) : sol praticable ; épouvantail (2 bois, 1 blé) : protège le blé mûr à 5 tuiles ou moins (voir « Agriculture ») ; établi (4 bois, 2 pierres) : fabriquer des outils, un bouclier, une lanterne, une barque, une selle, une pelle, un arc et des flèches (voir « Établi ») ; chaudron (3 fers, 2 pierres) : préparer des potions (voir « Potions ») ; fleurs (1 fleur), champignon (1 champignon) : replantés ; pousse d'arbre (1 pousse) : devient un arbre en 10 min ; pousse de blé (1 graine) : plantée, devient du blé mûr en 10 min ; ruche (4 bois, 1 fleur) : donne du miel près de fleurs (voir « Agriculture ») ; construire sur une tuile déjà posée (portail ouvert, pont, dallage…) rend son objet, comme `x` |
| `[`, `]` | choisir la tuile à construire (précédente, suivante, avec bouclage) ; la tuile et son coût s'affichent dans le panneau `you` (`build wall` / `cost 1 stone`, coût en rouge si le sac ne suffit pas) |
| `p` | signaler sa position à tous (effet sur sa tuile ; chacun lit la distance et la direction, au plus une fois par 2 s) |
| `r` | monter ton cheval ou en descendre, comme `/ride` (voir « Cheval ») |
| `x` | casser (arbre (1 fois sur 4, donne aussi 1 pousse d'arbre, `sapling`), pin (laissent une souche qui repousse en 10 min), pousse d'arbre (rend la pousse), souche (rien), roche, cactus, mur, porte (ouverte ou fermée), portail (ouvert ou fermé), lit, planches, clôture, panneau, torche, feu de camp, épouvantail, établi, chaudron (1 fer), ruche (vide : 1 bois ; pleine : 1 miel), coffre (vide seulement), fleurs, hautes herbes, buisson à baies, buisson nu (rien), champignon, pont (redevient de l'eau), nasse (vide : 1 bois ; pleine : 1 poisson ; redevient de l'eau), dallage (redevient du gravier), pousse de blé (rend la graine), blé mûr (1 blé et 1 graine) : rapporte bois, pierre, fibre, fleur, baie, champignon, graine ou blé ; face à un mouton : le tond, 1 fibre ; face à une vache : la trait, 1 lait (`milk`) ; face à une poule : 1 œuf (`egg`), elle fuit à 2 tuiles sauf d'un joueur qui porte une baie ; une fois toutes les 5 min par animal) ; sur un sol nu, avec une carte et une pelle : creuser (voir « Trésors ») ; avec une hache dans le sac, un arbre ou un pin rend 2 bois ; avec une pioche, une roche rend 2 pierres et donne parfois du fer (voir « Établi ») |
| `f` | lancer l'objet choisi (pierre par défaut, choisi avec `/throw`) dans la direction regardée, portée 6 tuiles (12 pour une flèche, avec un arc dans le sac) ; un animal sauvage touché par une pierre, du bois ou une flèche détale 8 s, un animal apprivoisé esquive |
| `t`, entrée | chat (entrée envoie, `esc` annule, `↑`/`↓` historique des messages envoyés) |
| `/` | chat prérempli avec `/` (commande) |
| `PgUp`, `PgDn`, `fin` | remonter, redescendre le journal, revenir en bas |
| `m` | carte du monde plein écran, centrée sur toi (`←↑↓→`, `wasd`, `hjkl`, `zqsd` déplacent la vue d'un chunk, `m` ou `esc` referme ; sans effet en incognito) |
| `F1` | aide : toutes les touches et la légende des glyphes (`F1` ou `esc` referme, `↑`/`↓`/`PgUp`/`PgDn` défilent ; sans effet en incognito) |
| `F2` | basculer le mode incognito |
| `esc` deux fois de suite (entre 0,15 et 2 s d'écart, toute autre touche annule ; esc maintenu ne quitte pas), `ctrl-c` | quitter (`ctrl-c` directement) |

Aliment par espèce (pour nourrir avec `e`, 1 pièce par repas, 60 s prêt à se reproduire, 5 min avant le repas suivant après une naissance ; les loups ne se reproduisent pas) :

| Aliment | Espèces |
|---|---|
| fleur | vache, mouton, lapin |
| baie | poule, canard, chien, renard |
| poisson | chat, loup |
| fibre | chèvre, lézard |
| champignon | cochon |
| blé | cheval |

Le cheval, en plaine et en prairie, s'apprivoise en deux gestes : nourris-le de blé (`e`), puis caresse-le (`e`) dans les 60 s, pendant qu'il mange sans bouger ; il te suit ensuite comme un chien. Avec une selle, il se monte (voir « Cheval »).

Un animal craintif ne fuit pas un joueur qui a son aliment dans le sac. Tout animal sauvage s'approche (jusqu'à 2 tuiles) du joueur le plus proche, à 6 tuiles ou moins, qui a son aliment dans le sac, de jour comme de nuit : pratique pour mener vaches et moutons dans un enclos.

Le canard nage : il entre sur l'eau peu profonde (jamais sur l'eau profonde).

## Cheval

`r` (ou `/ride`), face à ton cheval ou sur sa case, avec une selle (`saddle`, voir « Établi ») dans le sac, te met en selle (« You ride the horse. », ou son nom) ; `r` de nouveau te fait descendre, et le cheval te suit. À cheval, tu vas environ deux fois plus vite. Tu ne passes pas sur l'eau, même avec une barque, ni sur la case d'un autre animal ; un cactus pique toujours. Ta monture n'erre pas, ne fuit pas, ne broute pas et ne se reproduit pas. Un téléport (`/home`, `/spawn`, `/back`, `/tp`, évanouissement) te fait descendre : le cheval reste où il est, puis te suit (au-delà de 40 cases, il te rejoint). Si tu te déconnectes à cheval, il attend là (« stays » dans `/pets`) jusqu'à ce que tu le caresses ou le remontes. On ne monte que son propre cheval, à un seul.

## Agriculture

Casser des hautes herbes (`x`) donne de la fibre et, 1 fois sur 3, une graine. La graine se sème (`[` / `]` pour choisir la pousse de blé, puis `b`) sur de l'herbe, des hautes herbes ou de la terre, et aussi sur du sable s'il y a de l'eau à 3 tuiles ou moins. La pousse devient du blé mûr en 10 min, ou en 5 min s'il y a de l'eau (peu profonde ou non) à 3 tuiles ou moins. Casser le blé mûr donne 1 blé et 1 graine, et laisse de la terre.

Les vaches, moutons, chèvres, lapins, poules et chevaux sauvages broutent le blé mûr sur lequel ils marchent (« The cow eats the wheat. ») : la case redevient une pousse, qui remûrit. Un animal apprivoisé ne broute pas. Entoure ton champ de clôtures et d'un portail, ou plante un épouvantail (`b`, 2 bois + 1 blé) : le blé mûr à 5 tuiles ou moins de lui n'est pas brouté.

Face à un feu de camp, `e` cuisine la première recette que le sac couvre, dans cet ordre : 2 blés, 1 lait et 1 œuf donnent 1 gâteau (`cake`) ; 2 blés donnent 1 pain (`bread`) ; 1 poisson donne 1 poisson grillé (`grilled-fish`) ; 1 œuf donne 1 œuf au plat (`fried-egg`). Sans ingrédients, le journal liste les recettes. `/cook <plat>` choisit le plat, par exemple `/cook bread` pour garder le lait et l'œuf, et `/cook bread 5` en fait 5, ou ce que le sac permet.

La ruche (`b`, 4 bois + 1 fleur) produit du miel (`honey`) sans être semée : elle se remplit en 10 min s'il y a des fleurs à 3 tuiles ou moins (`b`, 1 fleur, pour en replanter), sinon elle attend qu'il y en ait. `e` face à une ruche pleine récolte 1 miel (« You collect 1 honey. ») et relance les 10 min ; si la pile de miel est pleine, la ruche reste pleine (« Your bag is full of honey. »). Face à une ruche vide, `e` dit « The hive is busy. », ou « The bees need flowers within 3 tiles. » sans fleurs proches. `x` détruit la ruche sans récolte à part : vide, elle rend 1 bois ; pleine, 1 miel ; il reste de la terre.

La nasse (`b`, 3 bois + 2 fibres, face à l'eau peu profonde) pêche seule : elle contient 1 poisson au bout de 5 min. `e` face à elle le prend (« You empty the trap: 1 fish. ») et relance les 5 min ; vide, « The trap is empty. » ; si la pile de poisson est pleine, elle reste pleine (« Your bag is full of fish. »). On ne passe pas dessus, même en barque, et elle irrigue un champ comme l'eau.

## Établi

L'établi (`b`, 4 bois + 2 pierres) sert à fabriquer des outils, un bouclier, une lanterne, une barque, une selle, une pelle, un arc et des flèches. `e` face à lui affiche seulement la liste des recettes, pour ne rien consommer par erreur. `/craft <objet> [n]` fabrique (`n` à la fois, ou ce que le sac permet) : une hache (`axe`) pour 2 bois et 3 pierres, une pioche (`pickaxe`) pour 3 bois et 3 pierres, un bouclier (`shield`) pour 3 fers et 2 bois, une lanterne (`lantern`) pour 2 fers et 1 fibre, une barque (`boat`) pour 8 bois et 4 fibres, une selle (`saddle`, voir « Cheval ») pour 6 fibres et 1 fer, une pelle (`shovel`, voir « Trésors ») pour 3 bois et 2 fers, un arc (`bow`) pour 4 bois et 6 fibres, une flèche (`arrow`) pour 1 bois et 1 fibre. Le fer (`iron`) se trouve en cassant une roche avec la pioche dans le sac (1 chance sur 6, « You also find 1 iron. ») ou en pêchant face à l'eau profonde (1 prise sur 6, « You fish up 1 iron. »). Avec la barque dans le sac, tu avances sur l'eau, profonde ou non ; si tu la perds au milieu d'un lac, tu continues à nager tant que tu restes sur l'eau, de quoi rentrer à terre. Les animaux qui te suivent attendent au bord, et si tu te déconnectes sur l'eau, tu reviens sur la rive s'il y en a une à 32 cases ou moins. L'arc sert tant qu'il est dans le sac : `/throw arrow`, puis `f`, tire une flèche à 12 tuiles ; elle est perdue, qu'elle touche ou non (sans arc : « You need a bow to shoot arrows. », rien n'est consommé). Le bouclier protège tant qu'il est dans le sac (voir « Points de vie »), la lanterne éclaire tant qu'elle y est (voir « Jour et nuit »). Les outils vont dans le sac et agissent tant qu'ils y sont, sans s'user : avec la hache, casser un arbre ou un pin rend 2 bois au lieu d'1 ; avec la pioche, casser une roche rend 2 pierres (un mur ou un dallage cassé rend toujours 1 pierre). Si la pile ne peut en recevoir qu'un (998), un seul est reçu.

## Potions

Le chaudron (`b`, 3 fers + 2 pierres ; cassé, il rend 1 fer) sert à préparer des potions. `e` face à lui affiche seulement la liste des recettes. `/brew <potion> [n]` prépare : une potion de vitesse (`speed-potion`) pour 3 baies et 1 miel, une potion de force (`strength-potion`) pour 3 champignons et 1 miel, une potion de discrétion (`stealth-potion`) pour 4 fleurs et 2 champignons.

`/drink <potion>` en boit une ; l'effet dure 60 s (boire la même remet 60 s, sans cumul ; des effets différents s'ajoutent) :

| Potion | Effet |
|---|---|
| `speed-potion` | à pied, tu avances aussi vite qu'à cheval (sans effet à cheval) |
| `strength-potion` | tes lancers qui blessent retirent 1 PV de plus, aux joueurs comme aux adversaires |
| `stealth-potion` | loups, gardiens et colosses ne te poursuivent plus ; lancer un objet y met fin aussitôt, et la frappe en zone d'un colosse te touche quand même |

La fin d'un effet s'affiche dans le journal. Un évanouissement ne les retire pas, une déconnexion si.

## Ruines

Environ un chunk sur 20 porte une ruine de 7 cases sur 7 (aucune quand un coin ou le centre tombe dans un lac, sur une rive, en montagne ou sur un sommet) : des murs en partie écroulés, un sol de gravier, un panneau et un coffre. Le coffre contient 3 objets différents parmi : bois (5 à 15), pierre (5 à 15), graine (2 à 6), pain (1 à 3), gâteau (1), fer (1 à 3), carte au trésor (1, `map`, voir « Trésors »). `e` liste le contenu, `/take <objet> [n]` le prend. Le coffre n'est rempli qu'une fois : vidé, il le reste. Le panneau (`e`) indique la ruine inexplorée la plus proche au moment de la découverte (« Another ruin lies 118 tiles NE. »), de quoi aller de ruine en ruine ; s'il n'y en a aucune à 12 chunks ou moins : « Nothing but wind beyond these walls. ». S'il y a un comptoir (voir « Comptoirs ») à 12 chunks ou moins, même déjà exploré, le panneau ajoute la distance et la direction de son étal (« Traders camp 210 tiles W. »), et de même pour un sanctuaire (« Sanctuary 300 tiles S. », voir « Sanctuaires »). Son texte ne change plus ensuite. Murs, panneau et coffre vide se cassent avec `x` comme ceux des joueurs.

Un gardien de pierre (`G`, `Ω` ou 🗿 selon le jeu de glyphes) veille sur chaque ruine. Il chasse de jour comme de nuit les joueurs à 8 cases ou moins, même dans la lumière et malgré une lanterne ; seul un joueur couché ou absent est ignoré. Sans proie, il reste immobile. En poursuivant quelqu'un, il peut sortir de la ruine, et il reste là où il s'arrête. Un chien ne l'effraie pas. Sa frappe retire 3 PV (voir « Points de vie »). Il bloque le passage : avancer vers lui au contact tourne seulement le joueur, de quoi le viser. On peut l'esquiver pour atteindre le coffre, ou le détruire avec des objets lancés qui blessent : il a 16 points de vie, soit 6 flèches, 8 pierres ou 16 bois (« Your stone chips the guardian (14/16). » ; un autre objet rebondit : « Your berry bounces off the guardian. »). À 0, il tombe en poussière (« The guardian crumbles to dust. ») et chaque joueur à 10 tuiles ou moins, ni couché ni absent, trouve 2 fers et 1 relique (`relic`) (« You find 2 iron and 1 relic in the rubble. ») ; l'auteur du dernier coup aussi, même de plus loin. 3 reliques s'échangent contre une amulette à l'étal d'un comptoir (voir « Comptoirs »). Il ne revient jamais. Ses points de vie ne sont pas sauvegardés : un gardien entamé les retrouve tous au redémarrage du serveur.

Dans un monde créé avant les ruines, elles apparaissent dans les chunks jamais modifiés ; là où un joueur est déjà passé à proximité, leur coffre est vide et leur panneau vierge. Seules les ruines jamais visitées reçoivent un gardien.

## Sanctuaires

Environ un chunk sur 150 porte un sanctuaire : une salle de 11 cases sur 11 (murs, sol de gravier, quatre torches, quatre piliers derrière lesquels se cacher), ouverte sur 3 cases au sud, aux mêmes endroits possibles que les ruines et jamais dans le même chunk qu'une ruine, un comptoir ou un trésor. Les panneaux des ruines indiquent le plus proche.

Un colosse (`K`, `Φ` ou 👹 selon le jeu de glyphes) se tient au centre. Il se comporte comme un gardien de pierre (voir « Ruines »), plus lent et plus fort : il chasse à 10 cases ou moins, et il a 60 points de vie, soit 20 flèches ou 30 pierres. Au contact de sa proie, il frappe le sol : chaque joueur à 2 cases ou moins de lui, ni couché ni absent, perd 4 PV (« The colossus slams the ground! »). Rester groupés au contact coûte donc cher. Sans personne à 10 cases ou moins, il se répare d'environ 3 PV toutes les 2 s. Détruit, il laisse 1 plastron de pierre (`stoneplate`, voir « Points de vie ») et 3 reliques à chaque joueur à 10 tuiles ou moins, ni couché ni absent, et à l'auteur du dernier coup. Il ne revient jamais ; entamé, il retrouve tous ses points de vie au redémarrage du serveur.

Dans un monde créé avant les sanctuaires, ils apparaissent dans les chunks jamais modifiés, et seuls les chunks jamais visités reçoivent un colosse. Le texte des panneaux déjà lus ne change pas.

## Trésors

Environ un chunk sur 30 cache un trésor enterré (jamais avec une ruine ou un comptoir, ni dans l'eau, sur une rive, en montagne ou sur un sommet). Les cartes se trouvent dans les coffres de ruine et s'échangent à l'étal d'un comptoir contre 5 miels. Avec une carte (`map`) dans le sac, `/read` indique le plus proche, à 12 chunks ou moins : « The cross lies 84 tiles NE. », « You stand on the cross. Step aside and dig. » quand tu es dessus, « The map shows nothing around here. » s'il n'y en a pas. La carte n'est pas consommée par la lecture. Pour déterrer : une pelle (`shovel`) et la carte dans le sac, face à la case, `x`. Ailleurs, sur un sol nu, « You dig and find nothing. » ; sans pelle, sur la bonne case, « You need a shovel to dig here. ». Sans carte, on ne trouve rien par hasard. Un arbre, une fleur ou une construction sur la case se casse d'abord ; un joueur ou un animal dessus empêche de creuser (« You can't dig there. »). La fouille consomme 1 carte, laisse un trou (infranchissable et définitif) et donne 5 fers, 2 gâteaux et 1 relique (« You dig up 5 iron and 2 cake and 1 relic! » ; ce qui dépasse une pile de 999 est perdu).

## Comptoirs

Environ un chunk sur 60 porte un comptoir : un petit abri de 5 cases sur 5 (murs, plancher, deux torches) avec un étal (`S`) au fond, aux mêmes endroits possibles que les ruines et jamais dans le même chunk. L'étal ne se casse pas et éclaire à 5 tuiles : les loups n'y entrent pas la nuit. `e` face à lui liste les échanges, `/trade <objet>` en fait un : 1 graine (`seed`) contre 3 baies, 1 gâteau (`cake`) contre 12 fleurs, 1 fer (`iron`) contre 3 pains, 1 lanterne (`lantern`) contre 4 poissons grillés, 1 amulette (`amulet`) contre 3 reliques (`relic`, voir « Ruines »), 1 carte (`map`, voir « Trésors ») contre 5 miels. Murs, plancher et torches se cassent avec `x`. Le panneau d'une ruine peut indiquer le comptoir le plus proche.

Dans un monde créé avant les comptoirs, ils apparaissent dans les chunks jamais modifiés ; le panneau d'une ruine peut donc désigner un comptoir absent d'un chunk déjà modifié.

## Points de vie

Un joueur a 10 points de vie (PV), pleins à la connexion et non sauvegardés. Foncer dans un cactus retire 1 PV (« Ouch! The cactus stings. ») ; recevoir un objet lancé (`f` ou `/throw`, portée 6 tuiles, 12 pour une flèche) retire 3 PV pour une flèche, 2 PV pour une pierre et 1 PV pour du bois (un autre objet va dans le sac sans blesser) ; une morsure de loup, la nuit, retire 2 PV (« The wolf bites you! », voir « Jour et nuit ») ; la frappe d'un gardien de pierre retire 3 PV (« The guardian strikes you! », voir « Ruines ») ; après un coup, on est invulnérable 1 s. Avec un bouclier (`shield`) dans le sac, chaque coup retire 1 PV de moins, mais toujours au moins 1 : une pierre ou un loup retirent 1 PV au lieu de 2, un gardien ou une flèche 2 au lieu de 3 ; plusieurs boucliers ne se cumulent pas. Un plastron de pierre (`stoneplate`) retire 2 PV à chaque coup, toujours au moins 1 perdu, sans se cumuler avec un bouclier ; aucune recette ne le donne, seul le colosse le laisse (voir « Sanctuaires »). Un coup réveille un dormeur. On regagne 1 PV toutes les 10 s après le dernier coup, toutes les 5 s avec une amulette (`amulet`) dans le sac ; plusieurs amulettes ne se cumulent pas. `/eat` mange un aliment du sac et rend aussitôt des PV (au plus 10) : gâteau 10, pain 5, poisson grillé 4, miel 4, œuf au plat 3, lait 2, baie, champignon, poisson ou œuf 1. À 0 PV, on s'évanouit : réveil au home (sinon au point d'apparition), ou juste à côté si la place est prise, avec tous ses PV et son sac intact, annoncé à tous ; `/back` ramène à l'endroit de la chute. Casser un cactus (`x`) ne blesse pas. Les PV s'affichent dans le panneau `you`, après le nom (`♥10`, `<3 10` en ASCII), en rouge vif et en gras à 3 ou moins.

## Météo

Le serveur alterne temps clair (5 à 15 min) et précipitations (3 à 10 min), annoncées dans le journal (`It starts raining.`, `The rain stops.`). Pluie ou neige selon le biome de chaque case (neige en taïga, toundra, montagne et sommet ; rien dans le désert), en particules sur la carte (pas en incognito). Non sauvegardée : temps clair au redémarrage du serveur.

## Jour et nuit

Le serveur fait tourner une heure du monde (un jour = `--day-length` secondes, 20 min par défaut), affichée `HH:MM` dans le titre du panneau `you`. La carte s'assombrit de 19:00 à 05:00 (transitions de 2 h), sauf dans un rayon de 6 tuiles autour du joueur et de 5 tuiles autour de chaque torche (`b`, 1 bois + 1 fibre) et étal de comptoir, et de 8 tuiles autour de chaque feu de camp (3 bois + 2 pierres). Une lanterne (`lantern`, voir « Établi ») dans le sac porte le rayon autour de toi à 10 tuiles ; tu ne vois pas la lumière des lanternes des autres joueurs. Pas d'assombrissement en incognito ni sans couleurs de carte. La nuit, les animaux sauvages dorment : ils errent beaucoup moins, mais fuient ou s'approchent toujours si on vient près d'eux.

La nuit, des loups apparaissent en forêt, en taïga et en toundra : toutes les 15 s, pour chaque joueur ni couché ni absent qui a moins de 2 loups sauvages à 40 tuiles ou moins, un loup peut surgir dans le noir, à une distance de 12 à 20 tuiles de lui (jamais à moins de 12 tuiles d'un joueur, ni sur une tuile éclairée par une torche, un feu de camp ou un étal de comptoir). Ils disparaissent au matin, au plus 15 s après 05:00. La nuit, un loup chasse le joueur le plus proche à 16 tuiles ou moins, en contournant les obstacles, et le mord au contact, au plus une fois toutes les 1,5 s environ. Il ignore un joueur éclairé (torche, feu de camp ou étal de comptoir), porteur d'une lanterne, couché ou absent, et n'entre pas dans la lumière pour chasser : reste près d'une torche, sème-le en marchant, ou lance-lui une pierre (il détale 8 s). Si ton sac contient un poisson, au contact il en vole un au lieu de mordre (« The wolf snatches a fish from your bag and runs off. ») et détale 30 s. Un chien ou un loup apprivoisé dont le maître est en ligne fait détaler les loups sauvages à 5 tuiles ou moins (« The dog barks at the wolf. »), même prié de rester sur place. De jour, ou quand il n'a pas de proie, un loup sauvage fuit les joueurs proches (4 tuiles ou moins), sauf ceux qui ont un poisson.

Pour apprivoiser un loup : lance-lui un poisson (`/throw fish`, puis `f`), puis caresse-le (`e`) pendant qu'il mange, dans les 60 s (« The wolf will follow you now. »). Tant qu'il mange, il reste immobile : il ne chasse pas, ne vole pas et ne fuit pas, même touché par une pierre. Un poisson volé dans ton sac ne le nourrit pas, et sans repas la caresse ne l'apprivoise pas. Apprivoisé, il te suit comme un chien et reste au matin ; relâché (`/release`) de jour, il disparaît. Les loups ne se reproduisent pas.

La nuit, `e` face à un lit couche le joueur (« alice goes to bed (1/2 asleep). ») ; quand au moins un joueur est couché et que tous les autres en ligne sont couchés ou absents (`/afk` compte comme couché, y compris au moment où on passe `/afk`), l'heure passe à 07:00 (« Everyone sleeps. Morning comes. »). Se déplacer, monter à cheval, lancer un objet, être téléporté, recevoir un coup, la casse du lit voisin ou le lever du jour relève le joueur ; la déconnexion du dernier éveillé réveille tout le monde au matin.

## Commandes de chat

Tab complète le dernier mot de la saisie avec le nom d'un joueur en ligne.

Un message qui commence par `/` est une commande (réponse visible par toi seul, sauf `/afk`, `/me`, `/roll`, `/msg`, `/r` et `/tp`, et `/give` et `/throw` qui préviennent aussi le joueur visé) :

| Commande | Effet |
|---|---|
| `/help` | liste les commandes |
| `/who` | joueurs en ligne, distance et direction (N, NE, E…) ; `(away)` si absent, `(asleep)` si couché |
| `/seen <nom>` | en ligne, ou depuis combien de temps un joueur est parti |
| `/afk` | te marque absent pour tous (`* alice is away.`, `(away)` dans `/who`), aussi automatique après 5 min sans action ; bouger, lancer un objet ou écrire un message public te remet présent (`* alice is back.`), `/afk` de nouveau aussi |
| `/me <action>` | action visible de tous : `* alice <action>` |
| `/roll [n]` | lance un dé de 1 à n (6 par défaut, 2 à 1000), résultat visible de tous : `* alice rolls 4 (1-6)` |
| `/msg <nom> <texte>` | message privé (le nom peut contenir des espaces) ; hors ligne : remis à sa prochaine connexion (au plus 20 messages en attente, conservés au redémarrage du serveur) |
| `/r <texte>` | répond au dernier joueur qui t'a envoyé un `/msg` |
| `/tp <nom>` | te téléporte à côté du joueur (nom entier, casse ignorée ; refusé si aucune tuile libre autour) |
| `/sethome` | mémorise ta position actuelle comme home (refusé sur l'eau ; un seul, écrasé à chaque appel ; conservé au redémarrage du serveur) ; `e` face à un lit fait de même |
| `/home` | te téléporte à ton home (ou sur la tuile libre voisine si elle est occupée, ou sur la rive s'il est sur l'eau) ; sans home : point d'apparition |
| `/spawn` | te téléporte au point d'apparition du monde (ou sur la tuile libre voisine), même avec un home posé |
| `/back` | te ramène là où tu étais avant ton dernier téléport (`/tp`, `/home`, `/spawn`, `/back`, `/tp` de l'hôte, évanouissement ; deux `/back` font l'aller-retour ; un point sur l'eau ramène sur la rive) ; oublié à la déconnexion |
| `/ride` | monte ton cheval (selle requise), ou descends (voir « Cheval ») |
| `/read` | distance et direction du trésor le plus proche, avec une carte (voir « Trésors ») |
| `/release` | libère l'animal apprivoisé que tu regardes (le tien uniquement) ; caresser son animal bascule suit / reste ; il perd son nom |
| `/pets` | tes animaux apprivoisés : distance et direction (`here` si à côté), « stays » s'il reste sur place |
| `/name <nom>` | nomme l'animal apprivoisé que tu regardes (le tien uniquement, 16 caractères max) ; ses messages utilisent ce nom |
| `/sign <texte>` | écrit sur le panneau que tu regardes (120 caractères max) ; se lit avec `e` |
| `/throw <objet>` | lance 1 objet de ton sac devant toi (`/throw berry`) et le choisit pour les lancers suivants avec `f` ; refusé si tu n'en as pas |
| `/cook <plat> [n]` | cuisine `n` (défaut 1) fois ce plat au feu de camp regardé (voir « Agriculture ») ; `e` prend la première recette possible |
| `/craft <objet> [n]` | fabrique `n` (défaut 1) fois cet objet à l'établi regardé (voir « Établi ») |
| `/brew <potion> [n]` | prépare `n` (défaut 1) fois cette potion au chaudron regardé (voir « Potions ») |
| `/trade <objet> [n]` | échange `n` (défaut 1) fois contre cet objet à l'étal regardé (voir « Comptoirs ») |
| `/drink <potion>` | boit 1 potion de ton sac, effet de 60 s (voir « Potions ») |
| `/eat [objet]` | mange 1 aliment de ton sac pour regagner des PV (voir « Points de vie ») ; sans objet : le plus nourrissant ; refusé si tes PV sont pleins |
| `/give <objet> [n]` | donne `n` objets (défaut 1) de ton sac au joueur regardé ou sur ta tuile (`/give wood 3`) ; refusé s'il t'en manque ou si sa pile dépasserait 999 |
| `/put <objet> [n]` | range `n` objets (défaut 1) de ton sac dans le coffre que tu regardes ; refusé s'il t'en manque ou si sa pile dépasserait 999 |
| `/take <objet> [n]` | reprend `n` objets (défaut 1) du coffre que tu regardes ; refusé s'il en manque ou si ta pile dépasserait 999 ; le contenu se lit avec `e` |

Un message privé reçu ou une ligne de chat qui contient ton nom fait sonner le terminal (cloche), sauf en incognito.

## Config client

Au premier lancement, un assistant pose quelques questions (symboles Unicode et emoji, couleurs, nom, serveur, incognito) et écrit le fichier de config. `--configure` le relance à tout moment (`docker compose run --rm client --configure` en docker) ; Échap quitte sans rien sauvegarder.

Fichier TOML (nom, serveur, glyphes, couleurs, incognito) ; un fichier invalide est renommé en `client.toml.bak` et l'assistant se relance :
`$IDK_CONFIG`, sinon `$XDG_CONFIG_HOME/idk-game/client.toml`, sinon `~/.config/idk-game/client.toml`.
En docker : volume `client-config` monté dans `/config` ; `/etc/localtime` est monté pour que le journal et l'horloge incognito affichent l'heure locale.

La carte explorée (biome de chaque chunk déjà vu, affichée par `m`) est gardée entre deux lancements : un fichier par monde, `maps/<seed en hex>.bin`, dans le dossier du fichier de config (`~/.config/idk-game/maps/` par défaut, `/config/idk-game/maps/` en docker, donc dans le volume `client-config`). Écrite toutes les 60 s et à la sortie, rechargée à la connexion ; supprime le fichier pour repartir d'une carte vierge.

## Mode incognito

Remplace l'interface par une fausse fenêtre d'éditeur de code (onglets, numéros de ligne, journal façon logs serveur, barre d'état), en niveaux de gris, avec la carte en ASCII. La connexion et le jeu continuent normalement.

La barre d'état déguise le sac en `deps:` et, seulement quand des points de vie manquent, ceux-ci en `checks 8/10`.

- `F2` : bascule à chaud (y compris en saisie de chat, le texte est conservé).
- `--incognito` : démarre dans ce mode (session seulement).
- Option `incognito` de la config (question de l'assistant) : mode de démarrage par défaut.

## Sauvegarde du monde

Le serveur sauvegarde toutes les 60 s et à l'arrêt (`ctrl-c`, SIGTERM ou fermeture de la fenêtre du terminal). Pour qu'il survive à la fermeture du terminal, lance-le avec `setsid` ou docker : `nohup` ne suffit pas, le serveur s'arrête (après sauvegarde) au SIGHUP. En docker, le monde vit dans le volume nommé `world` (`/data`) ; `docker compose down` le garde, `docker compose down -v` le supprime.

Copies tournantes : `world.bin.1` (la plus récente) à `world.bin.N`, `N` = `--backups` (défaut 3, 0 = aucune). Rotation au démarrage (après lecture réussie) puis toutes les 10 autosaves (10 min), pas à l'arrêt. Restauration manuelle : serveur arrêté, copier `world.bin.N` sur `world.bin`. Si `world.bin` est illisible, le serveur refuse de démarrer et indique les copies.
