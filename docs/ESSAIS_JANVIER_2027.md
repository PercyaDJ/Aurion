# Essais sur le Pi, mi-janvier 2027

But : faire en une journée et une nuit tout ce qui ne peut pas se prouver sans matériel, dans l'ordre qui fait perdre
le moins de temps. Si une étape échoue, les suivantes attendent : inutile de tester le toit si les fondations bougent.

Le banc virtuel (`tests/banc/`, voir [TESTS.md](TESTS.md)) a déjà joué les scénarios logiciels avec un vrai systemd. Il
reste ce qu'il simule : la caméra, le Wi-Fi, la clé USB, l'horloge et la consommation.

## À préparer avant le jour J

- [ ] Pi 4 ou Pi 5, HQ Camera, objectif, alimentation officielle, batterie, téléphone.
- [ ] Deux cartes SD : **EXPÉDITION** (on n'y touche pas) et **TEST** gravée avec l'image **1.20.3**, pour essayer la
      vraie mise à jour. Pourquoi deux cartes : [PROTOCOLE_TEST_PI5.md](PROTOCOLE_TEST_PI5.md), étape 0.
- [ ] Deux clés USB de test, sans photo à garder.
- [ ] Un testeur USB qui affiche les Wh.
- [ ] La dernière version publiée (merge de la PR, puis accord donné à la publication dans GitHub Actions).

## Matin : les fondations (environ 2 h)

| N° | Essai | Réussi si | Plan |
|---|---|---|---|
| 1 | Allumer la carte TEST en 1.20.3, rejoindre le Wi-Fi, lancer la vérification d'Aurion | *Prêt*, une vraie photo et son RAW sur la clé | V1, V2 |
| 2 | Mettre à jour depuis GitHub avec le partage de connexion du téléphone, attendre 5 min | *Diagnostics* affiche la dernière version, réglages conservés, version confirmée | V12, V17, V18 |
| 3 | Créer un mot de passe unique, enregistrer l'étiquette, scanner le QR code avec un autre téléphone | l'autre téléphone rejoint le Wi-Fi sans rien taper | nouveau |
| 4 | Cocher *Photos de surveillance réduites*, lancer 10 min en *Aurores seulement*, regarder le journal | aucune ligne « small watch frame refused » | V20 |
| 5 | Objectif vers une lampe forte, puis bouché, 5 min de nuit chacun | l'exposition baisse, puis remonte | nouveau |
| 5 bis | Pièce sombre, *Toute la nuit*, attendre la pose longue, puis éclairer le haut du cadre en vert (écran de téléphone) 3 min, puis éteindre | dans `event.jsonl`, `exposure_us` à 8 s ou moins sur la photo après la détection, `aurora_detected` reste vrai, pose longue de retour après l'extinction | nouveau |
| 5 ter | Objectif bouché aux trois quarts, 9 RAW aux mêmes réglages en passant la main dans la lumière, puis *Photos*, **Réduire le bruit** | le DNG de `PROPRE/` s'ouvre dans le logiciel de retouche aux mêmes couleurs, fond plus lisse, main nette ; noter la durée du calcul | nouveau |

## Après-midi : les pannes (environ 2 h 30)

| N° | Essai | Réussi si | Plan |
|---|---|---|---|
| 6 | Nuit de 30 min ; à 10 min, arracher la clé ; la rebrancher 5 min plus tard | les photos reprennent dans le même dossier, le bilan signale la perte | V19 |
| 7 | Même essai, mais rebrancher l'**autre** clé | la nuit continue sur la deuxième clé | nouveau |
| 8 | Nuit de 1 h ; couper le courant à 20 min ; rebrancher sans téléphone | reprise seule après 5 min, aucune photo illisible | V3, V6 |
| 8 bis | Pi 4 : juste après l'essai 8, avant d'ouvrir la page, lire l'heure dans le journal | « Horloge en retard après la coupure » si le Pi avait perdu l'heure, et la nuit continue jusqu'à la bonne fin | nouveau |
| 9 | Ne rien toucher 1 h, aucune page ouverte | Aurion s'éteint seul | nouveau |
| 10 | Pi 5 : rallumage par l'horloge, étapes 2 à 4 du protocole Pi 5 | « réussi » dans *Diagnostics* | V8 |

## Soirée et nuit : le réel

| N° | Essai | Réussi si | Plan |
|---|---|---|---|
| 11 | Mesures d'énergie, séries 3 à 6 de [PROTOCOLE_ENERGIE.md](PROTOCOLE_ENERGIE.md) (8 h, un autre jour si besoin) | tableau rempli | E1 |
| 12 | Une nuit complète dehors, sur batterie, avec les réglages habituels | bilan vert au réveil, Wh relevés | V1, E1 |
| 12 bis | Le matin : clé sur l'iPad, copie de la nuit vers le SSD, envoi sur le NAS, puis seulement suppression du dossier sur la clé, clé remise dans Aurion | l'accueil montre la place revenue, et une courte nuit s'enregistre | V1 |

## Si vous montez l'objectif 2,7 mm sans déformation

| N° | Essai | Réussi si | Plan |
|---|---|---|---|
| 17 | Même cadrage avec l'ancien et le nouvel objectif, de jour puis de nuit, à pose et ISO égaux | horizon droit, étoiles nettes jusque dans les coins, perte de lumière acceptable (f/2.8 au lieu de f/2.5) | nouveau |

## Si vous avez une caméra ZWO

| N° | Essai | Réussi si | Plan |
|---|---|---|---|
| 13 | La brancher sur un port USB bleu, allumer, faire un aperçu de jour | le nom de la caméra sur l'accueil, image nette, couleurs crédibles | nouveau |
| 13 bis | Bouchon en place, `aurion-asi capture` avec des poses de 32 µs à 20 s, aux gains 0, 119, 120, 180 et 268 | moyenne (`mean`) à 32 µs égale à celle des poses de 2 à 20 s, à 16 près. Plus haute : le garde-fou doit agir. Plus basse : voile clair, à corriger | nouveau |
| 13 ter | Feuille blanche en plein jour, en RAW | valeurs rouge, vert et bleu notées : elles remplacent les couleurs provisoires de l'ASI294MC | nouveau |
| 14 | Lancer la vérification d'Aurion, puis ouvrir le RAW dans votre logiciel habituel | *Prêt*, RAW lisible, durée d'une photo notée | nouveau |
| 15 | Nuit de 30 min ; débrancher la caméra 2 min, la rebrancher | les photos reprennent, le journal parle du câble | nouveau |
| 15 bis | Nuit de 1 h 30 ; débrancher la caméra 35 min, la rebrancher quand le Wi-Fi revient | un seul redémarrage, reprise dans le même dossier | nouveau |
| 16 | Une heure sur batterie, puis la même heure avec la HQ Camera | Wh relevés pour les deux caméras | E1 |
| 18 | Même ciel, même pose, HQ Camera puis ZWO, en RAW. | bruit nettement plus faible, couleurs crédibles | nouveau |

Mode d'emploi : [CAMERA_ZWO.md](CAMERA_ZWO.md).

## Au retour

*Diagnostics*, **Télécharger le rapport** : un seul fichier, avec le bilan, les versions et le journal. Y joindre le
numéro des essais ratés, le tableau d'énergie et une dizaine de RAW. Les seuils de détection (V4) se règlent ensuite sur
ces images.

**Décision** : essais 1 à 9 et 12 réussis, la version est bonne pour l'expédition. Un échec aux essais 2, 6 ou 8
bloque : la carte EXPÉDITION reste en version précédente.
