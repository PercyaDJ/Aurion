# Caméra USB ZWO (ASI585MC et caméras couleur de la même marque)

> **Jamais essayée sur une vraie caméra.** Le code est testé avec une fausse bibliothèque ZWO. La vraie bibliothèque
> arm64 se charge, mais aucune photo réelle n'a encore été prise. Essais prévus : [ESSAIS_JANVIER_2027.md](ESSAIS_JANVIER_2027.md).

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
- *Paysage, comme un 14 à 15 mm* : ASI294MC avec un Laowa 7,5 mm f/2. C'est l'objectif qui fait la différence : un grand
  capteur permet une focale plus longue, donc une ouverture plus large. Voir [HBOM.md](HBOM.md#kit-c).
- Pose la plus longue avant des étoiles filées avec ce montage : 28 s (règle NPF).

## Ce qui marche comme avec la HQ Camera

Aperçu, mise au point, nuit, RAW (DNG), darks, vérification d'Aurion, détection des aurores, timelapse. Les ISO gardent le
même sens : ISO 100 = gain 0 de la caméra, ISO 800 = gain 181 (unités de 0,1 dB).

## Ce qui change

| Point | Explication |
|---|---|
| Couleurs du JPEG | développées par Aurion, avec des valeurs mesurées sur **un autre module** équipé du capteur de l'ASI585MC ([libcamera de will127534](https://github.com/will127534/libcamera)). Avec l'ASI294MC, autre capteur, l'écart peut être plus grand. Le RAW reste la référence |
| Balance des blancs *Auto* | identique à *Lumière du jour* : un calcul automatique rendrait grise une aurore verte |
| Réduction de bruit du processeur d'image | sans effet : il ne voit pas les caméras USB. Celle d'Aurion fonctionne |
| Niveau de noir | mesuré par une pose très courte, au plus toutes les 20 minutes pour chaque gain |
| Taille d'un RAW | environ 17 Mo (ASI585MC), 25 Mo (ASI676MC), 23 Mo (ASI294MC) |

## Limites actuelles

- Caméras **monochromes** : refusées avec un message clair.
- Versions **refroidies** (Pro) : le refroidissement n'est pas piloté.
- Le temps mort entre deux poses et la consommation sont à mesurer.
- Pas de vidéo : Aurion prend des photos.
- Pi 5 sur une batterie 5 V / 3 A : courant USB trop juste, l'accueil le signale. Voir [HBOM.md](HBOM.md).

## Poses enchaînées

Avec une pause de 0 seconde entre les photos (réglage d'origine), la caméra reste ouverte : la pose suivante commence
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
le port et l'alimentation.

## Pour les développeurs

Voir [native/asi/README.md](../native/asi/README.md). Choix de la caméra : `src/camera.rs`. Photo : `src/cli/zwo_still.rs`.
Développement : `src/core/develop.rs`. Variables réservées aux tests : `AURION_ASI`, `AURION_ASI_LIB`, `AURION_USB_DIR`.
