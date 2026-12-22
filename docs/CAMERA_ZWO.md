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

## Ce qui marche comme avec la HQ Camera

Aperçu, mise au point, nuit, RAW (DNG), darks, vérification d'Aurion, détection des aurores, timelapse. Les ISO gardent le
même sens : ISO 100 = gain 0 de la caméra, ISO 800 = gain 181 (unités de 0,1 dB).

## Ce qui change

| Point | Explication |
|---|---|
| Couleurs du JPEG | développées par Aurion, avec des valeurs mesurées sur **un autre module** équipé du même capteur ([libcamera de will127534](https://github.com/will127534/libcamera)). Le RAW reste la référence |
| Balance des blancs *Auto* | identique à *Lumière du jour* : un calcul automatique rendrait grise une aurore verte |
| Réduction de bruit du processeur d'image | sans effet : il ne voit pas les caméras USB. Celle d'Aurion fonctionne |
| Niveau de noir | mesuré par une pose très courte, au plus toutes les 20 minutes pour chaque gain |
| Taille d'un RAW | environ 17 Mo |

## Limites actuelles

- Caméras **monochromes** : refusées avec un message clair.
- Versions **refroidies** (Pro) : le refroidissement n'est pas piloté.
- La caméra est ouverte puis refermée à chaque photo : le temps mort entre deux poses est à mesurer. Des poses vraiment
  enchaînées feront l'objet d'un autre lot.

## Si la caméra est perdue pendant la nuit

La nuit continue et chaque photo ratée est réessayée, avec des attentes de 30 secondes à 5 minutes entre les séries
d'essais. Une fois la caméra revenue, les photos reprennent à l'essai suivant. Le journal dit quoi vérifier : le câble,
le port et l'alimentation.

## Pour les développeurs

Voir [native/asi/README.md](../native/asi/README.md). Choix de la caméra : `src/camera.rs`. Photo : `src/cli/zwo_still.rs`.
Développement : `src/core/develop.rs`. Variables réservées aux tests : `AURION_ASI`, `AURION_ASI_LIB`, `AURION_USB_DIR`.
