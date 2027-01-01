# Caméra USB ZWO (ASI294MC, ASI585MC et caméras couleur de la même marque)

> **Jamais essayée sur une vraie caméra.** Le code est testé avec une fausse bibliothèque ZWO. La vraie bibliothèque
> arm64 a pris des photos devant une fausse prise USB (nom, taille, gains, poses enchaînées), mais aucune photo réelle
> n'a encore été prise. Essais prévus : [ESSAIS_JANVIER_2027.md](ESSAIS_JANVIER_2027.md).

## S'en servir

1. Branchez la caméra sur un port **bleu (USB 3)** du Raspberry Pi, avec son câble d'origine, sans rallonge ni multiprise USB.
2. Allumez. L'accueil affiche *Caméra ZWO ASI585MC détectée*.
3. Dans *Réglages photo*, carte *Objectif*, indiquez la focale et l'ouverture du nouvel objectif.

Rien d'autre à régler : dès qu'une caméra ZWO est branchée, c'est elle qui prend les photos, même si une HQ Camera est
aussi présente. Pour revenir à la HQ Camera : éteindre, débrancher la ZWO, rallumer.

La mise à jour doit être faite depuis GitHub ou avec la carte SD : le fichier seul `aurion-arm64` ne contient pas le
logiciel de la caméra ZWO.

## Quelle caméra ZWO ?

| | ASI676MC (IMX676) | ASI585MC (IMX585) | ASI294MC (IMX294) |
|---|---|---|---|
| Capteur | carré, 7,1 × 7,1 mm : un ciel rond y tient entier | 11,1 × 6,3 mm | **19,2 × 13 mm** |
| Taille d'un pixel | 2,0 µm | 2,9 µm | **4,63 µm** |
| Part de la lumière convertie, au mieux | 83 % | **91 %** | environ 75 % |
| Lumière stockée avant de saturer | 10 550 électrons par pixel | 40 000 | **63 700** |
| Bruit de lecture au plus bas | **0,56 électron** | 0,7 électron | 1,2 électron |
| Filtre infrarouge | intégré | à acheter | à acheter |
| Objectif | fisheye 2,5 mm, environ 170° | à acheter | à acheter |
| Consommation maximale | **1,36 W** | 2,86 W | 1,85 W |

- *Tout le ciel* : ASI676MC, prête à l'emploi.
- *Paysage, comme un 14 à 15 mm* : l'ASI294MC avec un Laowa 7,5 mm f/2 reçoit le plus de lumière, mais coûte plus de
  1 200 € sans le Pi, et pèse environ 350 g. Trop pour un kit de voyage : elle n'est pas dans la [liste d'achat](HBOM.md).

## Ce qui marche comme avec la HQ Camera

Aperçu, mise au point, nuit, RAW (DNG), darks, vérification d'Aurion, détection des aurores, timelapse. Les ISO gardent le
même sens : ISO 100 = gain 0 de la caméra, ISO 800 = gain 181 (unités de 0,1 dB).

## Ce qui change

| Point | Explication |
|---|---|
| Couleurs du JPEG | développées par Aurion, avec des valeurs mesurées sur **un autre module** équipé du capteur de l'ASI585MC ([libcamera de will127534](https://github.com/will127534/libcamera)). Pour les autres modèles, dont l'ASI294MC, ces mêmes valeurs sont **provisoires** et l'accueil le dit. Le RAW reste la référence : seule sa balance de départ est à reprendre |
| Balance des blancs *Auto* | identique à *Lumière du jour* : un calcul automatique rendrait grise une aurore verte |
| Réduction de bruit du processeur d'image | sans effet : il ne voit pas les caméras USB. Celle d'Aurion fonctionne |
| Rouge et bleu | laissés tels que le capteur les voit. D'origine, l'ASI294MC multiplie elle-même le bleu par 1,9, **même en RAW** : étoiles et reflets bleus coupés trop tôt. Aurion remet ce réglage à 1 avant chaque photo |
| Niveau de noir | mesuré par une pose très courte, au plus toutes les 20 minutes pour chaque gain |
| Taille d'un RAW | compressé sans perte : environ 12 Mo au lieu de 23 pour l'ASI294MC (calcul, voir plus bas) |

## ASI294MC (non refroidie)

Chiffres du [manuel ZWO, version 2.2](https://i.zwoastro.com/zwo-website/manuals/ASI294_Manual_EN_V2.2.pdf), sauf mention contraire.

| Point | Valeur | Conséquence dans Aurion |
|---|---|---|
| Capteur | 4144 x 2822 pixels de 4,63 µm, 19,2 x 13 mm | règle NPF calculée avec ces pixels |
| Convertisseur | 14 bits | RAW enregistré avec ses 16 384 niveaux, sans perte |
| Mode à faible bruit (HCG) | actif dès le gain 120 | commence à **ISO 400** dans Aurion. Mettre 400 en ISO minimal est à essayer : moins de bruit de lecture, mais une pose plus courte reçoit aussi moins de lumière |
| Consommation | 1,85 W au plus, par l'USB | à mesurer avec le Pi |
| Température | 40 °C au plus, stockage de -10 à 60 °C. Une [copie du manuel de la version Pro](https://www.manualslib.com/manual/1414452/Zwo-Asi294mc.html?page=6) annonce -5 à 45 °C en marche | le grand froid sort de ces limites : essai dehors nécessaire |

**Place sur la clé** : environ 12 Mo par RAW au lieu de 23,5. Compter 2,2 Go par heure par ciel calme (une photo
toutes les 20 secondes) et jusqu'à 10,8 Go par heure pendant une aurore forte (une toutes les 4 secondes). Une nuit très forte
remplit presque une clé de 128 Go : la vider chaque matin (tableau dans [GUIDE_EXPEDITION.md](GUIDE_EXPEDITION.md)). Calculé sur quatre ciels simulés avec le
bruit annoncé par ZWO ; la vraie taille dépend du bruit réel. Avant la première photo, l'accueil compte sans compression.

La compression est celle du format DNG (JPEG sans perte) : chaque pixel revient à l'identique. Relu pixel par pixel avec
LibRaw, le décodeur de nombreux logiciels de photo. À ouvrir une fois dans votre logiciel de retouche (essai 14).

**Niveau de noir à contrôler avant de s'y fier.** Aurion le mesure avec une pose de 32 µs. Des
[utilisateurs de ce capteur](https://www.iceinspace.com.au/forum/archive/index.php/t-210636.html) le disent irrégulier
sous 3 secondes, surtout entre les gains 120 et 150. ZWO n'en parle pas dans son manuel. Essai 13 bis.

**Garde-fou** : un noir trop haut boucherait les photos dans Lightroom, sans qu'on comprenne pourquoi. Aurion le compare
donc aux zones les plus sombres de chaque photo. S'il est au-dessus, il prend leur valeur et la garde pour les photos
suivantes. Un noir trop bas n'est pas corrigé : il donne un voile clair, qui se rattrape à la retouche.

## Objectif de 7,5 mm f/2 (très grand-angle, sans déformation)

Champ sur ce capteur : 104° × 82° (calcul). Dans *Réglages photo* : 7,5 mm et f/2. **Calculé, à vérifier sur de vraies étoiles** :
- pose maximale sans filé au centre : 28 s (règle NPF). Au bord large de l'image, un objectif qui garde les lignes droites
  étire le ciel, jusqu'à 2,6 fois : les étoiles y filent plus tôt ;
- coins sombres : essayés sur des ciels calculés avec dix fois moins de lumière dans les coins, couché et debout. Une aurore
  y reste vue, et ils n'en inventent pas ;
- réduction du bruit sur l'ordinateur : `aurion-studio` suit les étoiles en tenant compte de l'étirement du ciel au bord
  ([mesures sur images calculées](GUIDE_PHOTO.md#levier-4--combiner-plusieurs-photos)). La focale choisie est écrite dans
  chaque DNG : choisissez-la avant la première nuit. Dans la caméra, *Réduire le bruit* ne suit pas les étoiles.

## Chaleur du boîtier et objectif

Le Raspberry chauffe le boîtier fermé, et l'objectif avec. L'objectif n'a pas de thermomètre : Aurion lit celui du capteur,
juste derrière lui, à chaque photo. D'après le calcul du boîtier, l'objectif est 6 à 8 °C plus frais.

| Capteur | Ce que fait Aurion |
|---|---|
| 50 °C | l'accueil prévient (d'après la dernière photo, *Preview* comprise), le journal le note |
| 55 °C pendant 5 minutes | une photo par minute, aurore ou pas, jusqu'à redescendre sous 52 °C |
| 60 °C pendant 2 minutes, ou 3 photos de suite | la nuit s'arrête proprement, clé démontée, et ne reprend pas seule |

- Seuils réglables dans *Réglages photo* (`heat` dans les réglages). Ils viennent d'un calcul, pas d'une mesure.
- Une lecture absente, hors de -50 à 95 °C, ou plus chaude de 10 °C que le processeur est ignorée : un thermomètre en panne
  n'arrête pas une nuit, mais il ne protège plus non plus.
- `event.jsonl` garde les deux températures de chaque photo : `sensor_temp_c` et `cpu_temp_c`.
- À vérifier sur la vraie ASI294MC : que le modèle non refroidi donne bien sa température.

## Limites actuelles

- Caméras **monochromes** : refusées avec un message clair.
- Versions **refroidies** (Pro) : le refroidissement n'est pas piloté.
- Le temps mort entre deux poses et la consommation sont à mesurer.
- Pas de vidéo : Aurion prend des photos.
- Pi 5 sur une batterie 5 V / 3 A : courant USB trop juste, l'accueil le signale. Voir [HBOM.md](HBOM.md).

## Poses enchaînées

Pendant les aurores, les photos s'enchaînent sans pause : la caméra reste ouverte : la pose suivante commence
pendant qu'Aurion développe et enregistre la photo précédente. C'est un photographe qui déclenche pendant que son
assistant range. Le ciel est donc photographié presque sans trou, ce qui rend un timelapse plus fluide.

- La photo prise d'avance garde ses propres réglages, à un tiers de diaphragme près. Trop différente, ou vieille de plus
  de 10 secondes, elle est jetée et refaite.
- En RAW seul, le JPEG de contrôle est réduit de moitié : quatre fois moins de calcul.
- Avec une pause réglée, ou pendant la surveillance, la caméra est refermée entre les photos.

## Si la caméra est perdue pendant la nuit

La nuit continue et chaque photo ratée est réessayée, avec des attentes de 30 secondes à 5 minutes entre les séries
d'essais. Une fois la caméra revenue, les photos reprennent à l'essai suivant. Après trois photos ratées de suite, Aurion réinitialise la liaison
USB, comme si on débranchait le câble. Le journal dit quoi vérifier : le câble,
le port et l'alimentation. Après 30 minutes sans une seule photo, le Raspberry Pi redémarre, une fois par nuit, et la nuit
reprend dans le même dossier.

Panne définitive en voyage : passer à l'IMX477, voir [CAMERAS_DE_SECOURS.md](CAMERAS_DE_SECOURS.md).

## Pour les développeurs

Voir [native/asi/README.md](../native/asi/README.md). Choix de la caméra : `src/camera.rs`. Photo : `src/cli/zwo_still.rs`.
Développement : `src/core/develop.rs`. Variables réservées aux tests : `AURION_ASI`, `AURION_ASI_LIB`, `AURION_USB_DIR`.
