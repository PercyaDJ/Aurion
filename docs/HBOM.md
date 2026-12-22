# Liste d'achat (HBOM)

Prix TTC sans livraison, relevés le **22/12/2026**. Vérifiez avant de payer.

## 1. Quel kit ?

| | **Kit A : photo et timelapse** | **Kit B : science** |
|---|---|---|
| Caméra | HQ Camera M12 | ZWO ASI676MC |
| Ce que l'on voit | 100° × 83°, comme un **15 mm** plein format : paysage en bas, ciel au-dessus | environ 170°, tout le ciel dans un cercle |
| Image | lignes droites | courbée |
| Lumière reçue à pose égale (calcul, pas une mesure) | 1 | 3,4 à 4,7 |
| Encombrement | petite carte, reliée au Pi par une nappe | cylindre de 62 × 37 mm (sans l'objectif) et 126 g, câble USB |
| Prix complet | **environ 345 €** | **environ 710 €** |
| Essai réel | une nuit d'hiver, avec un autre objectif | jamais |

**Fisheye ou objectif droit ?** Le fisheye voit presque tout, mais courbe l'horizon, comme un judas de porte. L'objectif
droit voit moins large et garde l'horizon droit.

**Vous avez déjà une HQ Camera M12 ?** Horizon courbé : changez l'objectif (10,90 €). Trop de bruit : essayez d'abord les
[réglages contre le bruit](GUIDE_PHOTO.md) ; le kit B reçoit plus de lumière, mais courbe l'horizon.

## 2. Commun aux deux kits

| Article | Prix |
|---|---|
| [Raspberry Pi 4 Model B, 4 Go](https://www.kubii.com/en/nano-computers/2772-raspberry-pi-4-model-b-4gb-5056561800349.html) ([2 Go](https://www.kubii.com/en/nano-computers/2771-raspberry-pi-4-model-b-2gb-5056561800332.html) à 87,00 € : suffisant) | 124,80 € |
| [Carte micro-SD 32 Go](https://www.kubii.com/en/storage-device/4392-2099-official-raspberry-pi-sd-card-3272496319158.html) | 33,60 € |
| [Clé USB 3.0 128 Go, minuscule](https://www.ldlc.com/fiche/PB00251354.html) | 39,25 € |
| [Batterie UGREEN 25 000 mAh, 90597A](https://fr.ugreen.com/products/ugreen-batterie-externe-portable-usb-c-25000-mah-145w-3-sorties-cable) (prix et stock à vérifier) | 69,99 € |
| [Alimentation 15 W pour la maison](https://www.kubii.com/fr/alimentations/2678-1049-alimentation-officielle-usb-type-c-raspberry-pi-3272496300002.html) | 9,60 € |
| **Sous-total** | **277,24 €** |

Il faut aussi un trépied, un téléphone, et un ordinateur avec lecteur de carte
([lecteur USB, 8,94 €](https://www.kubii.com/fr/hub-cables-adaptateurs/4257-lecteur-de-carte-usb-30-a-vers-sd-tf-6922794755833.html)).

## 3. La caméra

### Kit A

| Article | Prix | Stock |
|---|---|---|
| [HQ Camera **M12**](https://www.reichelt.com/fr/fr/shop/produit/raspberry_pi_-_kamera_12mp_75_m12-fassung-339278) | 56,01 € | rupture, annoncée à partir du 15/01/2027 |
| [Objectif M12 2,7 mm f/2.8 **sans déformation**](https://www.berrybase.de/en/search?search=WS1132712), Waveshare WS1132712 ([fiche](https://www.waveshare.com/ws1132712.htm)) | 10,90 € | 7 pièces |

L'objectif officiel [2,7 mm f/2.5](https://www.kubii.com/en/objectives-supports/3881-1694-m12-mount-lenses-for-official-hq-camera-3272496313767.html)
(28,20 €) porte la même focale mais c'est un **fisheye**. Il est un peu plus lumineux (+25 %).

La HQ Camera **C/CS** marche aussi, mais aucun objectif droit de ce cadrage n'a été trouvé pour elle.

### Kit B

| Article | Prix | Stock |
|---|---|---|
| [ZWO ASI676MC](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi676mc-couleur-zwo_detail), fisheye et câble USB inclus | 431,10 € | oui |

### Et la ZWO ASI585MC ?

**Pas conseillée** : vendue sans objectif. Les objectifs trouvés sont un fisheye de 136°
([4,9 mm, 249 $](https://commonlands.com/products/5mm-c-mount-fisheye-lens)) ou un 6 mm droit de 353 g et 78 mm de long
([fiche](https://www.maxxvision.com/downloads//Objektive/Entozentrisch/Hikrobot/Hikrobot_MVL-KF0618M-12MPE.pdf)). Ensemble
trop cher ou trop gros pour un sac à dos. Comparaison : [CAMERA_ZWO.md](CAMERA_ZWO.md#quelle-caméra-zwo-).

## 4. Pour dehors

| Article | Prix | Attention |
|---|---|---|
| [Boîte étanche IP66/67, 220 × 170 × 110 mm](https://www.reichelt.com/fr/fr/shop/produit/boitier_plastique_220_x_170_x_110_mm-348355) | 29,24 € | à percer soi-même ; place à vérifier |
| [Boîtier à dôme Altair Sentinus](https://www.apm-telescopes.net/en/altair-sentinus-allsky-camera-dome-housing) | 189,05 € | demander si le Pi et la caméra y tiennent |
| [Bande chauffante USB](https://www.natureetdecouvertes.com/optique-astronomie/telescopes/accessoires-astronomie/bande-anti-buee-240mm-svbony-91993610) | 35,90 € | contre le givre ; sur la batterie, jamais sur le Pi |

Pi et HQ Camera sont garantis à partir de 0 °C, la ZWO à partir de -5 °C. En dessous, rien n'est garanti.

## 5. Matériel accepté

**Raspberry Pi 4 Model B ou Raspberry Pi 5, avec 2 Go de mémoire ou plus.** Toutes les versions au-dessus marchent.

| | Accepté | Refusé ou jamais essayé |
|---|---|---|
| Raspberry Pi | Pi 4 B : 2, 3, 4, 8 Go. Pi 5 : 2, 4, 8, 16 Go | versions 1 Go, Pi 2, Pi 3, Zero, 400, 500, Compute Module |
| Caméra | HQ Camera M12 et C/CS ; ZWO **couleur** USB (ASI676MC, 585, 678, 664, 662, 715, 533, 294) | ZWO monochromes et Air ; Camera Module 1, 2, 3 ; QHY, Player One |
| Carte micro-SD | 16 Go et plus | |
| Clé USB | USB 3.0, 128 Go et plus | |
| Batterie | 5 V / 3 A, 20 000 mAh, câble court | |

**Pi 5** : nappe caméra [SC1128](https://www.kubii.com/en/cables-adapters-converters/4116-1859-csi-mipi-camera-cable-for-raspberry-pi-5-3272496316669.html)
(1,32 €) et alimentation [27 W](https://www.kubii.com/en/power-supplies/4107-1818-power-supply-raspberry-pi-27w-usb-c-3272496315761.html)
(12,90 €) en plus. Avec une ZWO sur batterie, prenez un **Pi 4** : le Pi 5 ne donne alors que 0,6 A à ses ports USB,
contre 1,2 A pour le Pi 4.

ZWO Pro : le refroidissement n'est pas piloté.

## 6. Assembler et installer

1. Pi **débranché**. HQ Camera : nappe à fond, contacts vers les prises HDMI, loquet rabaissé. ZWO : port USB bleu.
2. Clé USB dans un port bleu, carte micro-SD sous le Pi, alimentation en dernier.
3. Suite : [installer Aurion](../README.md#2-installer-15-minutes-une-seule-fois). Une ZWO demande la version 1.22.0 ou plus.

Logiciels (SBOM) : `aurion-sbom.cdx.json` et `aurion-image-sbom.cdx.json`, dans chaque
[version publiée](https://github.com/PercyaDJ/Aurion/releases/latest).
