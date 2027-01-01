# Guide photo : bruit sur les RAW, timelapse et retouche

Ce guide explique comment Aurion est réglé pour un usage de photographe d'aurores : timelapse sur toute la nuit,
et retouche unitaire des images les plus fortes à partir des RAW.

## Choisir l'objectif (HQ Camera)

| Focale | Équivalent plein format | Largeur vue (objectif droit) | Pose max avant étoiles filées, à f/2.5 |
|---|---|---|---|
| 2,1 mm | 12 mm | 113° | 64 s |
| **2,7 mm** | **15 mm** | **99°** | **50 s** |
| 3,2 mm | 18 mm | 89° | 42 s |
| 4 mm | 22 mm | 76° | 34 s |
| 6 mm | 34 mm | 55° | 22 s |

- **Paysage et aurore** : 2,7 mm **sans déformation**. Un *fisheye* de même focale voit 140° de large, mais courbe l'horizon.
- **Ouverture** : f/2.8 ou moins. f/2.0 reçoit deux fois plus de lumière que f/2.8.
- Indiquez l'objectif dans *Réglages photo*, carte **Objectif** : Aurion prévient si la pose fait filer les étoiles (règle NPF).

## 1. Le principe : le RAW reste brut

Le DNG enregistré est exactement celui du capteur : **aucun traitement d'Aurion ne le modifie**, et le débruitage du
processeur d'image (`--denoise`) ne s'applique qu'au JPEG. Sur un RAW, le bruit se gagne à la prise de vue et se
retire au post-traitement. Aurion agit donc sur quatre leviers.

### Levier 1 : capteur froid
Le bruit thermique (courant d'obscurité) augmente avec la température du capteur, et la caméra HQ est vissée à côté
du processeur du Pi. Aurion garde le CPU quasiment au repos :
- analyse sur la miniature EXIF 320×240 au lieu de l'image 12 Mpx (environ 230 fois moins de calcul) ;
- aucun décodage ni ré-encodage des photos par défaut ;
- Wi-Fi coupé pendant la nuit.

Conseil matériel : écarter la caméra du Pi (nappe plus longue) ou isoler thermiquement les deux.

### Levier 2 : exposition « à droite », sans étoiles filées
Plus de lumière collectée = meilleur rapport signal/bruit. L'exposition automatique allonge d'abord le temps de pose,
et ne monte l'ISO qu'ensuite. Bornez :
- **temps de pose maximal** : règle NPF de l'objectif choisi dans *Réglages photo*, carte **Objectif** (avertissement sur l'accueil) ; pour des aurores rapides, 2 à 8 s ;
- **ISO maximal** : 1600 à 3200 sur l'IMX477 ; au-delà le bruit augmente plus vite que le signal.

**Aurores rapides : la priorité aurore** (*Réglages photo*, cochée par défaut, depuis la version 1.20.0). Une aurore
active filée sur 30 s perd ses rayons ; une pose courte toute la nuit perd le ciel profond. Aurion fait les deux :
- sans aurore, la pose longue (pose maximale réglée, bornée par la règle NPF de l'objectif) ;
- tant qu'une aurore est détectée, la pose descend vers 8 s, jusqu'à 4 s pour une aurore forte, et le gain monte
  pour garder la même luminosité, jusqu'au gain analogique maximal (ISO 2200) ;
- la pose courte arrive dès la photo qui suit la détection. Si le gain est déjà au maximum, la photo est plus sombre d'un
  coup : éclaircissez le RAW, la netteté est là. Dans un timelapse, ce saut se lisse au traitement ;
- ensuite, la pose change d'au plus 1/3 IL par image et l'image ne s'assombrit pas plus vite que la limite habituelle
  (5 % par image par défaut) ;
- après 60 secondes de pose sans aurore, la pose remonte de 1/3 IL par image et le gain redescend.

L'accueil l'indique pendant la nuit (« Priorité aurore : pose raccourcie à … »), `session.log` en donne les raisons
et `event.jsonl` le plafond de pose de chaque image (`shutter_ceiling_us`). Le seuil est celui de la détection
(sensibilité) : il reste à valider sur de vraies aurores. Avec le verrou d'exposition, la priorité aurore est sans
effet. Les photos d'aurore n'ont pas la même pose que les autres : Aurion propose leur propre série de darks, à la suite
de la première.

**Photos et timelapse la même nuit : le timelapse régulier** (*Réglages photo*). Par défaut, une photo suit l'autre et le
rythme change avec la pose : une vidéo accélère quand l'aurore arrive. Avec un rythme fixe, c'est un métronome. Pour une
photo toutes les 12 s :
- pose de 9 s au plus par ciel calme, 8 à 4 s pendant une aurore ;
- le saut de luminosité au début d'une aurore tombe à 1,2 IL au plus au gain maximal, contre 2,9 IL depuis une pose de 30 s ;
- environ 300 photos par heure, soit 4,2 Go par heure avec des RAW de 14 Mo ;
- le ciel calme reçoit 1,7 IL de lumière en moins par photo qu'à 30 s. Empiler trois ou quatre photos voisines la rend.

### Levier 3 : darks
Page *Cadrage (aperçu)*, section *Darks* : bouchon sur l'objectif, la caméra enregistre 10 à 30 poses noires en RAW **aux
réglages de la dernière preview** (même ISO, même temps de pose), dans `darks/` sur la clé. Soustraites au
post-traitement, elles retirent pixels chauds et bruit thermique des DNG. À faire juste avant ou juste après la nuit,
caméra à la même température.

**Rappel automatique après la nuit.** En fin de nuit, Aurion relève les réglages les plus fréquents des photos enregistrées
(ISO, temps de pose, et température moyenne) ; s'ils varient trop, il prend la moyenne. Il les écrit dans `session.log`. La température est celle du capteur, lue dans
les métadonnées de chaque photo (`SensorTemperature`, depuis la version 1.16.0) ; si la caméra ne la donne pas, Aurion
prend celle du processeur, voisine, et l'encadré l'indique (*capteur* ou *processeur*). Au prochain allumage, l'accueil affiche l'encadré **Faites vos darks** avec ces valeurs :
bouchon sur l'objectif, le bouton *Lancer 10 darks* les enregistre dans `darks/` à ces réglages exacts. L'encadré
disparaît dès que la série est terminée, ou avec *Ignorer*. Une série faite depuis la page *Cadrage* à d'autres
réglages ne l'efface pas. Si l'exposition a varié pendant la nuit (exposition non verrouillée), l'encadré le signale
avec l'écart minimum et maximum.

**Deux séries quand il y a eu des aurores.** Leur pose est plus courte que celle du ciel calme : un dark à la moyenne des
deux ne va à aucune photo, comme une pointure 41 pour un pied de 39 et un de 43. Aurion enchaîne donc 10 darks aux
réglages du ciel calme, puis 10 à ceux des aurores : gardez le bouchon et la page ouverte. Page fermée entre les deux,
l'encadré propose la deuxième série au retour. Le script `calibrer.ssf` utilise le premier master dark ; pour les photos
d'aurore, choisissez dans Siril celui dont le nom porte leur pose. Une nuit sans photo enregistrée (mode *Aurores seulement* sans aurore) ne demande pas de
darks.

Idéal : faire les darks dès l'allumage du matin, dehors, avant que la caméra ne se réchauffe. La température affichée
sert de repère ; elle n'est pas disponible sur un PC ou en simulation.

Logiciels qui les utilisent : Sequator (Windows), Siril (Windows, macOS, Linux), PixInsight, Starry Landscape Stacker (macOS).

**Master dark calculé par Aurion** (depuis la version 1.16.0). À la fin d'une série réussie, Aurion calcule sur le
Pi, à partir des DNG de la série :
- `darks/master/master_dark_ISO<iso>_<pose>s_T<température>.fits` : la médiane pixel à pixel des darks, en valeurs
  brutes du capteur (niveau de noir compris, comme dans les DNG), avant tout dématriçage. La température du nom est
  celle du capteur arrondie à 5 °C (`T35`), `Tinconnue` si elle n'est pas connue. L'en-tête FITS contient `EXPTIME`,
  `ISOSPEED`, `CCD-TEMP`, `DATE-OBS` (UTC), `BAYERPAT`, `INSTRUME`, `STACKCNT` (nombre de darks) et `ROWORDER`.
- `darks/master/hot_pixels_ISO<iso>_<pose>s_T<température>.txt` : la liste des pixels chauds, ceux dont la valeur
  dépasse la médiane de l'image + k fois l'écart absolu médian (MAD, au moins 1). k vaut 6 par défaut (paramètre
  `hot_k` de `POST /api/darks`, de 2 à 50). Format texte : lignes de commentaire commençant par `#` (règle, médiane,
  seuil, nombre), puis une ligne `x y value` par pixel, coordonnées dans le DNG depuis le coin haut gauche.

Les DNG d'origine ne sont jamais modifiés. Le calcul se lit sur la page (*Calcul du master dark : x %*) ; le bouchon
peut être retiré dès que les poses sont terminées. En cas d'échec du calcul, les DNG restent utilisables comme avant.

**Utiliser le master dark dans Siril.** Le FITS s'utilise comme un master dark déjà empilé : il n'est pas nécessaire
de réempiler les DNG de `darks/`.
- Il ne convient qu'aux images prises au même ISO, au même temps de pose et à une température proche (le nom du
  fichier les donne).
- Siril accepte un master dark avec la commande `calibrate` et son option `-dark=` (fichier du master), et sait
  détecter les pixels chauds à partir de ce master avec l'option `-cc=dark`. Options vérifiées dans le code source de
  Siril (`src/core/command_def.h`, novembre 2026). Dans l'interface graphique, le master dark se choisit dans l'étape
  de prétraitement ; les libellés dépendent de la version de Siril.
- **Script par nuit** (depuis la version 1.17.0) : à la fin d'une nuit avec des RAW, Aurion écrit
  `sessions/<nuit>/calibrer.ssf`. Il convertit les DNG de `RAW/` en séquence Siril dans `siril/`, puis les calibre
  avec le master dark aux ISO et pose moyens de la nuit et à la même tranche de 5 °C (à défaut, le plus proche en
  température aux mêmes ISO et pose ; s'il n'existe pas encore, le script donne le nom du master à faire). Résultat :
  la séquence `pp_brut` dans `siril/`. Un script Siril s'exécute dans le dossier courant de Siril et non dans celui du
  script : choisir d'abord le dossier de la nuit comme dossier de travail, ou lancer
  `siril-cli -d <dossier de la nuit> -s calibrer.ssf`. Commandes et options vérifiées dans le code source de Siril
  1.4.0 (fichiers cités en tête du script). **À valider** avec de vraies nuits dans Siril.
- Le fichier des pixels chauds d'Aurion n'est pas au format « bad pixel map » de Siril (option `-cc=bpm`) : il sert
  de rapport lisible et pour de futurs traitements d'Aurion.
- Sens de l'image : le FITS est écrit lignes du bas vers le haut, avec `ROWORDER = 'BOTTOM-UP'`, comme Siril range
  lui-même un RAW qu'il ouvre (lecture vérifiée dans son code source). Le master doit donc se superposer aux images
  que Siril convertit depuis les DNG. **À valider** sur une vraie nuit : après calibration, les pixels chauds doivent
  disparaître et non se dédoubler.

### Levier 4 : combiner plusieurs photos
Deux façons, à utiliser après le tri, sur les seules photos choisies. Les RAW d'origine ne sont jamais modifiés.

| | Dans la caméra | Sur l'ordinateur |
|---|---|---|
| Lancement | *Photos*, puis **Réduire le bruit** (ou les 10 premières de *Meilleures aurores*) | commande `aurion-photo` |
| Ce qu'elle fait | combine jusqu'à 9 photos voisines | superpose d'abord les étoiles, combine, puis nettoie ce qui a bougé |
| Où le bruit baisse | paysage et ciel immobile | partout |
| Résultat | `PROPRE/…_PROPRE9.dng` | `DEBRUITE/…_DEBRUITE9.dng` |

Combiner, c'est décalquer neuf fois le même dessin : là où les traits se superposent, la moyenne efface les tremblements.
Là où le modèle a bougé (rayon, étoile, satellite), Aurion ne garde que la photo choisie, nette mais avec son bruit.
L'ordinateur s'occupe de ce reste : dans chaque petit carré, il sépare le motif du grain. Aucun modèle appris, donc aucun
détail inventé.

**Mesures**, 9 photos à 12 s d'écart. Bruit divisé par, et part du détail gardée :

| Scène | Dans la caméra | Sur l'ordinateur |
|---|---|---|
| Vrais mouvements d'aurore, grand capteur : rayons | 1,0 et 100 % | 4,4 et 98 % |
| Ciel calculé, grand capteur : rayons fins | 1,0 et 100 % | 3,0 et 97 % |
| Ciel calculé, grand capteur : paysage | 2,4 et 100 % | 2,7 et 96 % |
| Ciel calculé, petit capteur peu lumineux : rayons fins | 1,0 et 100 % | 3,6 et 88 % |
| Ciel calculé, petit capteur peu lumineux : paysage | 2,8 et 100 % | 5,2 et 78 % |

Pour les vrais mouvements, la mesure est la netteté des rayons. Ils viennent des images TREx RGB de l'université de Calgary
([trex-imager-readfile](https://github.com/ucalgary-srs/trex-imager-readfile)). **Le bruit, lui, est simulé** : rien n'a encore
été essayé sur un vrai RAW d'Aurion.

**Les étoiles, jusqu'aux bords.** Entre deux photos le ciel tourne. Avec un très grand-angle, faire tourner l'image ne suffit
pas : comme sur une carte du monde, les bords sont étirés. Pour 92 secondes d'écart avec le 7,5 mm, la meilleure rotation
laisse encore de 5 à 16 pixels au bord selon le cadrage (calcul). `aurion-photo` replace donc chaque pixel sur la voûte du
ciel, la fait tourner à sa vitesse connue, puis revient à l'image. Le pôle, la focale exacte, la déformation et le type
d'objectif (droit ou fisheye) sont retrouvés sur les étoiles des photos. Le sol et l'aurore, qui ne tournent pas avec le
ciel, restent en place.

Images entièrement calculées, 3 nuits avec la ZWO et le 7,5 mm, 2 avec l'IMX477, 9 photos à 11,5 s d'écart, nettoyage complet :

| Mesure | Sans suivre les étoiles | En les suivant |
|---|---|---|
| ZWO, bord : éclat gardé, étoiles moyennes | 49 % | 96 % |
| ZWO, bord : étoiles faibles encore visibles | 12 % | 71 % |
| ZWO, bord : largeur d'une étoile (2,9 px en vrai) | 4,1 px | 3,2 px |
| ZWO, centre : éclat gardé, étoiles moyennes | 95 % | 96 % |
| ZWO, centre : étoiles faibles encore visibles | 85 % | 96 % |
| IMX477, bord : étoiles faibles encore visibles | 56 % | 96 % |
| IMX477, centre : étoiles faibles encore visibles | 95 % | 98 % |

« Visible » : au moins la moitié de l'éclat gardée. Le détail des rayons (98 à 99 %) et leur bruit ne changent pas. Les
étoiles les plus faibles, à peine au-dessus du bruit, disparaissent encore souvent au bord : `--force 0` les garde.

Sur un petit capteur dans le noir, le nettoyage complet emporte une partie du détail. Baisser alors `--force`.

**La commande** (Windows, Linux ou Mac, sans carte graphique) :

```
aurion-photo RAW\aurora_….dng [autres photos] [--voisines DOSSIER] [--sortie DOSSIER] [--force 0..100] [--focale MM] [--darks DOSSIER] [--refaire] [--json]
```

- Les photos voisines sont cherchées dans le même dossier, et dans celui de `--voisines` si le tri a déplacé les photos
  choisies. Elles gardent leur nom d'origine : 90 secondes d'écart au plus, mêmes réglages à 15 % près. Une photo seule est nettoyée aussi, avec un résultat moins bon.
- `--force` : 100 par défaut, 70 garde plus de grain et de détail, 0 combine seulement.
- `--focale` : focale de l'objectif en mm (7.5 ou 7,5). Inutile avec la ZWO si l'objectif est choisi dans *Réglages photo* :
  elle est écrite dans chaque DNG. À donner pour l'IMX477, dont les DNG ne la contiennent pas. Sans elle, ou avec
  trop peu d'étoiles (nuages), les étoiles ne sont pas suivies : résultat comme avant, et la commande le dit.
- `--json` : une ligne par photo, pour un autre logiciel. Code de sortie 1 si une photo a échoué.
- Pour une image de l'ASI294MC : environ 40 secondes avec 4 cœurs, et 2 Go de mémoire quand les étoiles sont suivies (machine de test, pas un PC réel).
- DNG à matrice de Bayer seulement. Les CR3 du Canon R6 ne sont pas lus.

**Dans les deux cas** :
- Le master dark le plus proche est choisi seul : ISO et pose dans un rapport de 1,6 au plus, 10 °C d'écart au plus. Sa
  force est réglée sur les pixels chauds de la photo. Sans dark, les pixels chauds restent : ils sont au même endroit sur
  toutes les photos. Faites donc les darks avant.
- `RAW/` ne change pas : le timelapse et `calibrer.ssf` ne voient pas ces fichiers. Un fichier déjà calibré ne doit pas
  l'être une seconde fois dans Siril.
- Dans la caméra, à lancer hors de la nuit. Une nuit ne démarre pas pendant le calcul.

**Avec un autre logiciel** :
Pour une image fixe très propre : empiler 4 à 8 RAW consécutifs dans Sequator ou Siril (le bruit baisse d'environ √N).
Aurion peut aussi produire un JPEG empilé (`_STACKn.jpg`, réglage *Empilement JPEG*) pour un aperçu immédiat.
Désactivé par défaut (calcul, mémoire et batterie).

- **Moyenne** (depuis 1.16.0) : en lumière linéaire, avec rejet, pour chaque pixel, de la valeur la plus haute puis de
  la plus basse seulement si elles s'écartent de plus de 2,5 écarts types des autres : avions et satellites
  disparaissent sans jeter les bonnes images.
- **Recalage sur les étoiles** (depuis 1.17.0) : le ciel tourne autour du pôle céleste. Avec l'objectif 2,7 mm, un
  pixel couvre environ 118" et le ciel tourne de 15"/s à l'équateur céleste : sans recalage, 8 poses de 30 s filent les
  étoiles sur une trentaine de pixels au plus. Aurion repère les étoiles de la première image de la pile (la
  référence) et de chaque image suivante, les apparie par triangles et tourne l'image pour la superposer à la
  référence avant de l'ajouter. Seule la zone ciel (réglage *Zone analysée*, 65 % du haut par défaut) est tournée :
  le sol reste en place.
- Chaque image est décrite dans `session.log` : `EMPILEMENT image 00042 : recalée, rotation 0.125°, centre (…),
  31 étoiles appariées sur 50, résidu 0.40 px`, ou la raison pour laquelle elle est ignorée.

Limites :
- **Peu d'étoiles** (nuages, Lune, crépuscule, ciel lumineux) : une image où Aurion ne trouve pas 8 étoiles, ou ne
  peut pas apparier au moins 6 d'entre elles, est **ignorée** et la raison va dans `session.log`. Une pile se ferme
  toujours après N images proposées : elle contient alors moins d'images (2 au minimum, sinon elle est abandonnée).
  Si c'est la référence qui a moins de 8 étoiles, la pile entière est faite sans recalage (il n'y a pas d'étoiles à
  filer) ; la pile suivante prend une nouvelle référence.
- **Aurore qui bouge** : l'aurore n'est pas recalée, seules les étoiles le sont. Une aurore rapide reste floue dans
  l'image empilée, comme sans recalage ; pour la garder nette, empiler peu d'images (2 à 4).
- **Fisheye** : le recalage tourne l'image entière d'un même angle. C'est exact quand le pôle céleste est au centre
  de l'image ; ailleurs, la projection du fisheye déforme la rotation. Un calcul sur un fisheye équidistant (le modèle
  du vrai objectif 2,7 mm n'est pas connu) donne un écart de l'ordre de 0,75 px après 4 minutes et 1,5 px après
  8 minutes, pôle à 15° du centre. Au-delà de 1,5 px d'écart moyen, l'image est ignorée : les piles longues
  (beaucoup d'images ou un long intervalle) perdent leurs dernières images. **À mesurer sur une vraie nuit** :
  les résidus sont dans `session.log`.
- **Mémoire et temps** : environ 380 Mo en pleine résolution pendant la pile. Sur PC, le recalage d'une image
  (détection des étoiles, appariement, rotation) prend environ 0,7 s ; `aurion bench` le mesure sur le Pi.

## 2. Réglages timelapse

| Réglage | Recommandation | Pourquoi |
|---|---|---|
| Format | RAW seul (défaut) | DNG pour la retouche et le timelapse ; les miniatures de la galerie sont gardées. RAW + JPG si vous voulez aussi des JPEG |
| Balance des blancs | Lumière du jour (défaut) | identique sur toute la séquence : pas de scintillement de couleur, même balance « as shot » dans tous les DNG |
| Verrouiller l'exposition pendant la capture | activé pour une séquence continue | zéro scintillement ; la rampe jour/nuit se fait ensuite (LRTimelapse, Lightroom). Désactive la priorité aurore. Avec un lieu choisi, le verrou attend que le Soleil passe sous -15° |
| Priorité aurore | activée (défaut), sauf exposition verrouillée | rayons nets pendant l'aurore, ciel profond le reste de la nuit, changement borné par image |
| Intervalle | 5 à 10 s pour une aurore active, 20 à 30 s sinon | fluidité contre place disque |
| Mode | SAFE (toute la nuit) | FILTER ne commence qu'après détection et peut manquer le début |

Sans verrou, l'exposition s'adapte lentement (3 à 5 % par image au maximum) : acceptable pour un timelapse, avec un
léger lissage en post-traitement. Pour une exposition totalement manuelle : ISO min = ISO max et pose min = pose max.

**Commencer au crépuscule** (depuis la version 1.20.0). Avec « Du crépuscule à l'aube », un lieu choisi et la case
« Commencer dès le crépuscule nautique », la nuit démarre quand le Soleil passe sous -6°. Tant que le Soleil reste
au-dessus de -15° (rampe crépusculaire, dès qu'un lieu est choisi), l'exposition suit la baisse de lumière sans lissage,
au plus 15 % de plus par image, et le verrou attend : il ne fige l'exposition qu'une fois la nuit noire. La détection
reste suspendue au-dessus de -6° et ses seuils relevés jusqu'à -12°, comme avant. Le taux réel de la baisse de lumière
au crépuscule n'a pas été mesuré : à valider sur une vraie tombée de nuit.

## 3. Retrouver les aurores les plus fortes

*Photos*, onglet **Meilleures aurores** (ou accueil, *Voir les plus belles*) : les images sont classées par score de détection (force et étendue de la
couleur verte, rouge ou violette dans le ciel). Le bouton **Télécharger les RAW (top)** récupère en ZIP les DNG et JPEG
des 30 meilleures, prêts pour une retouche unitaire.

Le score est aussi enregistré pour chaque image dans `sessions/<nuit>/event.jsonl` (champ `aurora_score`, et
`frame_number` qui correspond au numéro dans le nom du fichier).

## 4. Ce qui reste à valider sur le terrain

Les réglages par défaut reposent sur la documentation de `rpicam-still` et sur des images synthétiques. À confirmer
lors des premières nuits : seuils de détection (la zone analysée est désormais réellement de 65 % du ciel), taille réelle
des DNG, et apport effectif des darks sur votre capteur, seuil qui déclenche la priorité aurore et rendu du
timelapse quand la pose change, suivi réel du crépuscule. Voir PLAN_ACTION.md.
