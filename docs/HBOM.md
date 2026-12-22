# HBOM : tout ce qu'il faut acheter

De la commande à la première photo : choisir un kit (1), commander (2), assembler (4), installer (5).

Prix TTC hors livraison et stocks relevés le **22/12/2026** sur les pages des vendeurs, sauf mention contraire. Ils
changent vite : vérifiez avant de payer.

**Ce qui est prouvé :** une nuit d'hiver complète avec un Pi 4, la HQ Camera M12 et la batterie UGREEN. Le reste est
accepté par le logiciel et testé avec du matériel simulé, mais **aucune caméra ZWO n'a encore pris de photo avec Aurion**.

## 1. Choisir son kit

| Kit | Pour qui | Ce que l'on voit | Prix |
|---|---|---|---|
| **A. HQ Camera** | débuter, dépenser peu | ciel large (jusqu'à 160° en diagonale selon l'objectif) | environ 420 € |
| **B. ZWO ASI676MC** (conseillé) | tout le ciel, sans bricolage optique | environ 170°, un cercle complet | environ 710 € |
| **C. ZWO ASI585MC** | grand angle détaillé vers l'horizon nord | 136° sur 74° | environ 790 € + objectif importé |

### ASI676MC ou ASI585MC pour les aurores ?

Le **capteur** de l'ASI585MC est le meilleur des deux. Mais une photo d'aurore dépend de l'ensemble capteur et objectif,
et l'ASI676MC arrive avec le sien, monté et adapté à son format.

| | ASI676MC (IMX676) | ASI585MC (IMX585) |
|---|---|---|
| Forme du capteur | carré, 7,1 × 7,1 mm : un ciel rond y tient entier | allongé, 11,1 × 6,3 mm : fait pour un paysage |
| Taille d'un pixel | 2,0 µm | **2,9 µm**, deux fois plus de surface |
| Part de la lumière convertie, au mieux | 83 % | **91 %** |
| Lumière stockée avant de saturer | 10 550 électrons par pixel | **40 000**, presque quatre fois plus |
| Bruit de lecture au plus bas | 0,56 électron | 0,7 électron |
| Filtre infrarouge | intégré | à acheter |
| Objectif | fisheye 2,5 mm, environ 170° | à acheter |
| Consommation maximale | **1,36 W** | 2,86 W |

Sources : fiches [ASI676MC](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi676mc-couleur-zwo_detail)
et [ASI585MC](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi585mc-couleur-zwo_detail).

**Avec les objectifs de cette liste** (calculs, pas des mesures) :

- *Aurore faible* : à temps de pose égal, un pixel de l'ASI676MC reçoit de 1,1 à 1,5 fois le signal de l'ASI585MC. Son
  objectif plus ouvert compense ses petits pixels. L'ouverture dépend des sources : f/1.2 pour la
  [table d'indi-allsky](https://github.com/aaronwmorris/indi-allsky/blob/main/docs/wiki/Lens-Information.md), f/1.4 pour
  [Astronomics](https://astronomics.com/products/zwo-asi676mm-monochrome-all-sky-camera) sur la version monochrome.
- *Aurore très vive* : l'ASI585MC garde plus de marge avant de brûler les verts. Avec l'ASI676MC, il faut poser moins
  longtemps.
- *Cadrage* : l'ASI676MC voit une aurore où qu'elle soit. L'ASI585MC en voit moins, mais avec plus de détails.

**Choix conseillé** : l'ASI676MC pour surveiller tout le ciel. L'ASI585MC si vous visez l'horizon nord en format
paysage, et acceptez de payer et de monter l'optique. Aucune comparaison des deux sur une vraie aurore n'a été trouvée.

## 2. La liste de courses

### Commun aux trois kits

| Article | Référence | Prix | Stock |
|---|---|---|---|
| **Raspberry Pi 4 Model B 4 Go** | [Kubii, PI44GB](https://www.kubii.com/en/nano-computers/2772-raspberry-pi-4-model-b-4gb-5056561800349.html) | 124,80 € | oui |
| ou la version 2 Go, suffisante | [Kubii](https://www.kubii.com/en/nano-computers/2771-raspberry-pi-4-model-b-2gb-5056561800332.html) | 87,00 € | oui |
| **Carte micro-SD 32 Go officielle** | [Kubii, SC1628](https://www.kubii.com/en/storage-device/4392-2099-official-raspberry-pi-sd-card-3272496319158.html) | 33,60 € | oui |
| **Clé USB 3.0 128 Go** SanDisk Ultra Fit | [LDLC, SDCZ430-128G-G46](https://www.ldlc.com/fiche/PB00251354.html) | 39,25 € | oui |
| ou 256 Go, plusieurs nuits | [Kubii, SC2141](https://www.kubii.com/fr/support-de-stockage/4981-raspberry-pi-flash-drive-3272496326347.html?group%5B55%5D=356) | 67,20 € | oui |
| **Batterie** UGREEN 25 000 mAh 145 W, réf. 90597A | [UGREEN](https://fr.ugreen.com/products/ugreen-batterie-externe-portable-usb-c-25000-mah-145w-3-sorties-cable) | 69,99 € (vu dans leur catalogue, fiche non lue) | non vérifié |
| **Alimentation de maison** 15 W | [Kubii, blanche UE](https://www.kubii.com/fr/alimentations/2678-1049-alimentation-officielle-usb-type-c-raspberry-pi-3272496300002.html) | 9,60 € | oui |

Sous-total avec le Pi 4 de 4 Go : **277,24 €**. Il faut aussi un trépied photo, un téléphone, et un ordinateur qui lit
les cartes micro-SD (sinon : [lecteur USB, 8,94 €](https://www.kubii.com/fr/hub-cables-adaptateurs/4257-lecteur-de-carte-usb-30-a-vers-sd-tf-6922794755833.html)).

### Kit A : HQ Camera

| Article | Référence | Prix | Stock |
|---|---|---|---|
| **HQ Camera version C/CS** | [Welectron (Allemagne), SC1220](https://www.welectron.com/Official-Raspberry-Pi-HQ-Camera) | 51,90 € | sur commande, 11 à 13 jours ouvrés |
| **Objectif 3,2 mm f/2.0 monture CS**, très large | [Kurokesu (Lituanie), L002-F-3.2-CS](https://www.kurokesu.com/item/L002-F-3.2-CS) | 89,54 € | à confirmer |
| ou objectif officiel 6 mm f/1.2, champ serré, plus lumineux | [Kubii, SC0124](https://www.kubii.com/en/objectives-supports/2952-official-6mm-wide-angle-lens-3272496301498.html) | 28,80 € | oui |
| ou fisheye 1,55 mm f/2.0, ciel entier 185° | [Kurokesu, L008-F-1.55-CS](https://www.kurokesu.com/item/L008-F-1.55-CS) | 146,41 € | à confirmer |

**Total : environ 419 €** avec l'objectif 3,2 mm, 358 € avec le 6 mm.

La **version M12**, celle qui a été testée, est en rupture chez les quatre vendeurs consultés. Reichelt l'annonce à
partir du 15/01/2027 : [56,01 €](https://www.reichelt.com/fr/fr/shop/produit/raspberry_pi_-_kamera_12mp_75_m12-fassung-339278),
à compléter par l'[objectif M12 2,7 mm f/2.5](https://www.kubii.com/en/objectives-supports/3881-1694-m12-mount-lenses-for-official-hq-camera-3272496313767.html)
(28,20 €, en stock). **Si vous avez déjà une HQ Camera M12, gardez-la.**

### Kit B : ZWO ASI676MC, tout le ciel

| Article | Référence | Prix | Stock |
|---|---|---|---|
| **ZWO ASI676MC**, avec fisheye 2,5 mm et câble USB 3.0 de 2 m | [Pierro-Astro, ZWASI676MC](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi676mc-couleur-zwo_detail) | 431,10 € (479 € hors promotion) | oui |
| câble USB 3.0 de 1 m, facultatif, plus pratique dans un boîtier | [LDLC, USB3SAB1M](https://www.ldlc.com/fiche/PB00223187.html) | 17,95 € | oui |

**Total : environ 708 €**, sans rien d'autre à acheter pour l'optique.

### Kit C : ZWO ASI585MC, grand angle

| Article | Référence | Prix | Stock |
|---|---|---|---|
| **ZWO ASI585MC** | [Pierro-Astro, ZWASI585MC](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi585mc-couleur-zwo_detail) | 431,10 € (479 € hors promotion) | oui |
| **Bague ZWO T2 vers C/CS** | [Robtics (Pays-Bas)](https://www.robtics.nl/fr/adapters/zwo-t2-to-cs-or-c-adapter) | 17,00 € | oui |
| **Filtre anti-infrarouge 1,25"**, sinon les couleurs sont fausses | [Pierro-Astro, ZWIRCUT](https://www.pierro-astro.com/materiel-astronomique/promotions/filtres-anti-infrarouges-ir-cut-ir-block-613_detail) | 40,50 € | oui |
| **Porte-filtre T2**, ZWT2-1.25AD | [Optique Unterlinden](https://www.telescopes-et-accessoires.fr/bagues-de-conversion/9185-bague-d-adaptation-zwo-t2-pour-filtre-3175mm-6977641321099.html) | 22,50 € | oui |
| **Objectif 4,9 mm f/2.2 monture C**, 136° × 74° | [Commonlands (États-Unis), CIL505](https://commonlands.com/products/5mm-c-mount-fisheye-lens) | 249 $ + port, TVA et douane | oui |

**Total : environ 788 € + l'objectif.**

**À ne pas commander sans une confirmation écrite du vendeur** : aucune source ne montre que le filtre, son support et
la bague tiennent ensemble dans les 11 mm disponibles derrière l'objectif. N'y montez pas d'objectif **CS** : les avis se
contredisent sur la mise au point. Pas d'objectif trouvé en stock en Europe qui soit à la fois lumineux, très large et
assez grand pour ce capteur.

### Dehors toute la nuit (conseillé)

| Article | Prix | Remarque |
|---|---|---|
| [Boîtier Altair Sentinus avec dôme](https://www.apm-telescopes.net/en/altair-sentinus-allsky-camera-dome-housing) | 189,05 €, 2 à 4 semaines | se visse sur un trépied. Prévu pour la HQ Camera ; **demandez avant d'acheter si une ZWO et un Pi 4 y tiennent**. Étanchéité IP non publiée |
| [Bande chauffante USB SVBONY SV172](https://www.natureetdecouvertes.com/optique-astronomie/telescopes/accessoires-astronomie/bande-anti-buee-240mm-svbony-91993610) | 35,90 € | contre la buée et le givre. À brancher sur la **batterie**, jamais sur le Pi. Réduit l'autonomie |
| [Boîte étanche IP66/67, 220 × 170 × 110 mm](https://www.reichelt.com/fr/fr/shop/produit/boitier_plastique_220_x_170_x_110_mm-348355) | 29,24 € | solution à bricoler, couvercle plat transparent, sans dôme |

**Le froid :** les fabricants garantissent le Pi 4 à partir de 0 °C, la HQ Camera à partir de 0 °C et les ZWO à partir de
-5 °C. En dessous, cela peut marcher (une nuit d'hiver l'a montré avec le Pi 4 et la HQ Camera), mais rien ne le garantit.
Un boîtier fermé, avec la batterie dedans, garde la chaleur.

## 3. Ce qui est accepté, ce qui ne l'est pas

### Raspberry Pi

**Règle simple : un Raspberry Pi 4 Model B ou un Raspberry Pi 5, avec 2 Go de mémoire ou plus.** Tout ce qui est
au-dessus marche aussi, mais n'apporte rien : 4 Go suffisent largement.

| Modèle | 1 Go | 2 Go | 3 Go | 4 Go | 8 Go | 16 Go |
|---|---|---|---|---|---|---|
| **Pi 4 Model B** (4 cœurs à 1,5 GHz ou plus) | non | oui | oui | **conseillé** | oui | n'existe pas |
| **Pi 5** (4 cœurs à 2,4 GHz) | non | oui | n'existe pas | oui | oui | oui |

| Non accepté | Pourquoi |
|---|---|
| Versions 1 Go | mémoire trop juste avec l'empilement de photos ; pas essayées |
| Pi Zero 2 W, Pi 3, Pi 2 | mémoire ou USB 3 insuffisants. Piste à part pour le Zero : [ETUDE_PI_ZERO.md](ETUDE_PI_ZERO.md) |
| Pi 400, Pi 500, Compute Module 4 et 5 | jamais essayés ; connecteurs ou formats différents |

Aurion vérifie la carte : l'accueil affiche une alerte si elle n'est pas dans la liste.

**Pi 4 ou Pi 5 ?** Une batterie USB-C courante donne 5 V / 3 A. Voici ce qu'il en reste pour les prises USB :

| | Pour la caméra et la clé USB | Avec une ZWO |
|---|---|---|
| **Pi 4 sur batterie** | 1,2 A | **oui** |
| **Pi 5 sur batterie 5 V / 3 A** | 0,6 A | **non** avec l'ASI585MC (jusqu'à 0,57 A à elle seule) ; à la limite avec l'ASI676MC (0,27 A, plus la clé) |
| **Pi 5 sur l'alimentation 27 W** | 1,6 A | oui, mais il faut une prise |

Aucune batterie annonçant 5 V / 5 A n'a été trouvée. **Avec une ZWO sur batterie, prenez donc un Pi 4.** Sources : la
[documentation Raspberry Pi](https://www.raspberrypi.com/documentation/computers/raspberry-pi.html) et
[Pierro-Astro](https://www.pierro-astro.com/materiel-astronomique/cameras-astro/cameras-planetaires/cam%C3%A9ra-asi585mc-couleur-zwo_detail)
(au maximum 2,86 W pour l'ASI585MC et 1,36 W pour l'ASI676MC).

**Le Pi 5 garde un avantage** avec la HQ Camera : il doit se rallumer seul chaque soir (pas encore vérifié). Il demande :

| Article pour un Pi 5 | Prix |
|---|---|
| [Raspberry Pi 5 4 Go](https://www.kubii.com/fr/cartes-nano-ordinateurs/4106-1831-raspberry-pi-5-3272496315938.html) | 139,80 € |
| [Nappe caméra 200 mm pour Pi 5, SC1128](https://www.kubii.com/en/cables-adapters-converters/4116-1859-csi-mipi-camera-cable-for-raspberry-pi-5-3272496316669.html) (HQ Camera seulement) | 1,32 € |
| [Alimentation officielle 27 W, SC1152](https://www.kubii.com/en/power-supplies/4107-1818-power-supply-raspberry-pi-27w-usb-c-3272496315761.html), à la place de la 15 W | 12,90 € |
| [Pile d'horloge officielle, SC1163](https://www.kubii.com/en/cells-batteries/4110-rtc-battery-for-raspberry-pi-5-5056561803739.html) : garde l'heure sans courant | 6,00 € |

Sur un Pi 4, l'heure vient du téléphone à chaque connexion. Le module d'horloge
[DS3231](https://www.reichelt.com/fr/fr/shop/produit/raspberry_pi_-_module_horloge_en_temps_reel_rtc_ds3231sn-224214)
(4,73 €) reste une option à régler à la main, pas encore validée : [GUIDE_EXPEDITION.md](GUIDE_EXPEDITION.md).

### Caméras

| Caméra | Capteur | Statut |
|---|---|---|
| **HQ Camera M12** (IMX477) | 6,3 × 4,7 mm, 1,55 µm | **éprouvée une nuit d'hiver** |
| HQ Camera C/CS (IMX477) | le même | acceptée : même capteur, autre monture |
| **ZWO ASI676MC** | 7,1 × 7,1 mm, 2,0 µm | acceptée, à essayer |
| **ZWO ASI585MC** | 11,2 × 6,3 mm, 2,9 µm | acceptée, à essayer |
| ZWO ASI585MC Pro (648 €) | le même | acceptée **sans refroidissement** : il demande du 12 V / 3 à 5 A et n'est pas piloté. Inutile en hiver |
| ZWO ASI678MC, ASI664MC, ASI662MC, ASI715MC | plus petits | reconnues par le même logiciel, jamais essayées |
| ZWO ASI533MC, ASI294MC et Pro | plus grands | reconnues, mais lourdes, chères et sans objectif adapté dans cette liste |
| ZWO **monochromes** (MM) | | refusées avec un message |
| ZWO Air | | non : caméra autonome liée à l'application ASIAIR |
| Camera Module 1, 2, 3, Global Shutter, IMX585 sur nappe | | non : jamais essayées, réglages prévus pour la HQ Camera |
| QHY, Player One, reflex | | non : autre logiciel nécessaire |

### Le reste

| Élément | Minimum accepté |
|---|---|
| Carte micro-SD | 16 Go, de marque |
| Clé USB | USB 3.0, 128 Go. Un RAW pèse environ 24 Mo (HQ), 17 Mo (ASI585MC) ou 25 Mo (ASI676MC) |
| Batterie | **5 V / 3 A en USB-C**, 20 000 mAh, câble USB-C court et épais |
| Port de la caméra ZWO | USB 3.0 (bleu), sans rallonge ni multiprise |
| Système | Raspberry Pi OS 64 bits, Bookworm ou Trixie. L'image Aurion le contient déjà |

## 4. Assembler (environ 20 minutes, sans soudure)

Le Raspberry Pi reste **débranché** pendant tout le montage.

1. **Carte micro-SD** : préparée à l'étape 5, puis dans le lecteur sous le Pi.
2. **Clé USB** : dans un port bleu.
3. **Caméra**
   - *Kit A* : nappe insérée à fond dans le connecteur *CAMERA* du Pi, contacts vers les prises HDMI, loquet rabaissé.
     Avec un objectif CS, **retirez la bague C-CS** ; avec un objectif C, laissez-la.
   - *Kit B* : le câble USB dans l'autre port bleu. L'objectif est déjà monté.
   - *Kit C* : filtre vissé dans son support, support et bague sur la caméra, objectif vissé dans la bague, câble USB
     dans l'autre port bleu.
4. **Trépied** : les trois caméras ont un pas de vis standard (1/4 de pouce). Kits B et C : visez le zénith pour le ciel
   entier, l'horizon nord pour un grand angle.
5. **Alimentation** : en dernier, sur la prise USB-C du Pi.

## 5. Installer

**Le plus simple : l'image prête à l'emploi.** Avec [Raspberry Pi Imager](https://www.raspberrypi.com/software/), écrivez
[aurion-raspios-arm64.img.xz](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-raspios-arm64.img.xz) sur la
carte micro-SD, sans réglage personnalisé. Mettez-la dans le Pi, branchez : l'installation est automatique. Aucune
commande à taper.

**Ou une seule commande**, sur un Raspberry Pi OS Lite 64 bits déjà connecté à internet :

```bash
curl -fsSL https://raw.githubusercontent.com/PercyaDJ/Aurion/main/scripts/get.sh | sudo bash
```

Ensuite, dans les deux cas :

1. Sur le téléphone, rejoignez le Wi-Fi **Aurion**. Mot de passe **aurora2024** avec l'image ; avec la commande, il est
   affiché à la fin de l'installation.
2. La page s'ouvre seule, sinon <http://aurion.local>.
3. Attendez que **Vérification d'Aurion** affiche **Prêt**.
4. *Réglages photo*, carte *Objectif* : indiquez la focale et l'ouverture.
5. Faites la mise au point sur une étoile, puis **Lancer la nuit**.

Les kits B et C demandent Aurion **1.22.0 ou plus récent**.

## 6. À vérifier avec le vrai matériel

Ces points n'ont pas de réponse avant les [essais de janvier](ESSAIS_JANVIER_2027.md) :

- couleurs et temps entre deux photos avec une ZWO ;
- autonomie : consommation réelle d'une ZWO sur batterie ;
- stabilité USB. Un utilisateur d'un autre logiciel a vu son
  [ASI676MC se bloquer sur un Pi 5](https://github.com/aaronwmorris/indi-allsky/issues/2697). Aurion réinitialise la
  liaison USB après trois photos ratées, sans garantie que cela suffise ;
- place du Pi, de la batterie et d'une ZWO dans le boîtier Sentinus.

## La liste des logiciels (SBOM)

Elle accompagne chaque [version publiée](https://github.com/PercyaDJ/Aurion/releases/latest) : `aurion-sbom.cdx.json` pour
l'application, `aurion-image-sbom.cdx.json` pour l'image de la carte SD. La bibliothèque des caméras ZWO est décrite dans
[native/asi/README.md](../native/asi/README.md).
