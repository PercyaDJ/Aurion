# Reconnaissance des aurores : comment, et mesurée sur quoi

## L'idée

Un orchestre joue toujours un peu trop grave ou trop aigu selon la salle. On ne juge donc pas une note seule, on la
compare aux autres. Aurion fait pareil avec la couleur : chaque zone du ciel est comparée **au reste de la même photo**.

La couleur suivie va du vert au magenta. Les nuages éclairés par une ville (orange), la Lune (blanche) et le crépuscule
(bleu) glissent de l'orange au bleu, jamais vers le vert. Une aurore, si : l'oxygène ajoute du vert seul, les
aurores rouges et violettes ajoutent du rouge et du bleu sans vert.

## Le calcul (`src/core/detection.rs`)

1. Miniature d'analyse, zone ciel découpée en 16 x 12 cases. Lumière linéaire moyenne de chaque case, sans les 10 %
   de pixels les plus brillants (étoiles). Lune et lampes saturées masquées,
   cases presque noires (montagne, coins sombres, bouchon) laissées de côté.
2. Teinte de la case : `ln V - (ln R + ln B) / 2`. C'est un rapport : la pose ne le change pas.
3. Contraste : moyenne des 6 cases les plus vertes, moins le ciel de la photo (quart des cases le moins vert).
   Une lumière dont le vert est plus faible que le rouge ou le bleu perd de son contraste : un orange de lampe ou un bleu
   de nuit très saturés passaient sinon pour du vert. Exception : quand la lumière ajoutée au ciel est nettement verte
   (1,7 fois le rouge et le bleu), une aurore pâle devant un ciel bleu.
4. Seuil : 8 fois le grain du ciel (écart habituel entre deux cases voisines), entre 0,10 et 0,25. Un ciel lisse
   laisse passer une aurore plus faible. Côté magenta : 10 fois le grain, entre 0,15 et 0,30, et seulement sur des
   cases plus lumineuses que le ciel. Ciel vert partout : seuil fixe de 0,55 sur la teinte.
5. Au moins 2 blocs de 4 x 3 cases touchés, puis hystérésis (maintien à 0,7) et porte du crépuscule.

Les réglages experts gardent leur sens : baisser un seuil rend la couleur plus facile à détecter, dans la même
proportion. La confiance, qui raccourcit la pose, suit le contraste de l'aurore.

## Les mesures

| Images | Avant | Après |
|---|---|---|
| Vraies photos, aurore nette (14 cadrages) | 11 | **14** |
| Vraies photos, aurore faible (15 cadrages) | 7 | **15** |
| Vraies photos sans aurore (30 cadrages) : fausses alertes | 19 | **1** |
| Vraie aurore filmée pendant 1 h, une image toutes les 12 s (301) | 284, en 7 morceaux | **301, d'un seul tenant** |
| Composition : vraie aurore + vrai ciel de Lune, ciel aussi clair que celui de l'aurore (42) | 23 | **40** |
| Même composition, ciel 2 fois plus clair | 11 | **40** |
| 4 fois plus clair | 7 | **37** |
| 8 fois plus clair | 1 | **28** |
| 16 fois plus clair | 0 | **20** |

« Avant » compte, pour la Lune, le seuil relevé de 1,5 qu'appliquait Aurion à la pleine Lune. Il est supprimé : la
Lune noie déjà l'aurore, relever le seuil la cachait une deuxième fois.

**Sources** : dépôt [zliobaite/Aurora-detection](https://github.com/zliobaite/Aurora-detection) (licence MIT), photos de
la caméra plein ciel de Longyearbyen (Svalbard) marquées National Institute of Polar Research, et vidéo du 4 décembre
2013 marquée KHO. Les photos ne sont pas copiées ici : `testdata/aurores_svalbard/` ne contient que la couleur moyenne
de 192 cases par cadrage, assez pour rejouer la mesure dans les tests.

Ces chiffres sont ceux de la première version. La règle ajoutée ensuite les garde (aurores, vidéo, Lune) et ramène les
fausses alertes de 1 à 0 sur 30.

## Contrôle sur des photos inconnues (26 décembre 2026)

194 photos de nuit prises par beaucoup d'appareils et de lieux, étiquetées avant tout calcul. Une moitié, tirée au sort
par photographe, a servi à corriger. L'autre, dite de contrôle, n'a servi qu'à mesurer.

| Photos | Contrôle, avant | Contrôle, après | Toutes, avant | Toutes, après |
|---|---|---|---|---|
| Aurores vues | 16 sur 17 | **16 sur 17** | 45 sur 46 | **45 sur 46** |
| Fausses alertes : étoiles, Lune, nuages | 18 sur 31 | **8 sur 31** | 40 sur 64 | **21 sur 64** |
| Fausses alertes : crépuscule | 8 sur 11 | **5 sur 11** | 21 sur 24 | **14 sur 24** |
| Fausses alertes : ville | 21 sur 23 | **15 sur 23** | 44 sur 48 | **34 sur 48** |
| Fausses alertes : photo noire (bouchon) | 0 sur 7 | **0 sur 7** | 0 sur 12 | **0 sur 12** |

La première mesure (1 fausse alerte sur 30, Svalbard) était donc trop optimiste. Le crépuscule compte moins en vrai :
Aurion suspend la détection quand le Soleil est au-dessus de -6°, ce que `aurion replay` ne simule pas. La ville reste le
point faible : façades et lampadaires dans le cadre.

**Source** : [Open Images](https://storage.googleapis.com/openimages/web/index.html), photos Flickr sous licence
CC BY 2.0. `testdata/nuits_openimages/` contient la couleur moyenne des cases, l'auteur et la page de chaque photo, pas les
photos.

## Ce que ces mesures ne prouvent pas

- Photos inconnues : JPEG souvent retouchés (couleurs poussées), cadrages choisis par un photographe. Étiquettes posées à
  l'oeil par Claude, sur de petites vignettes. Une seule photo par scène, sans la mémoire d'une photo à l'autre.

- Svalbard : 15 photos sur 8 nuits, un seul lieu, une autre caméra. Cinq cadrages par photo, donc pas 59 images indépendantes.
- Les étiquettes (nette, faible, aucune) ont été posées à l'oeil par Claude. 16 cadrages douteux sont exclus.
- Les seuils ont été choisis sur ces mêmes photos. De 7 à 10 fois le grain, toutes les aurores restent vues, avec 2 à 0
  fausses alertes. La vidéo, elle, n'a pas servi au réglage.
- Les compositions sous la Lune sont calculées, pas photographiées.
- Peu testés : neige au sol, montagnes, lampes vertes. La lueur verte naturelle du ciel peut déclencher.
- Aucune image d'Aurion. La IMX477 et l'ASI294MC restent à vérifier.

## Rejouer sur ses propres photos

```bash
aurion replay /chemin/vers/les/photos > resultat.csv
```

Une ligne par photo JPEG (aurore ou non, score, couleur), dans l'ordre des noms, avec les réglages de la caméra. Rien
n'est modifié. Prévu pour des photos grand-angle : un texte incrusté ou le bord rond d'une caméra plein ciel donne de
fausses alertes. C'est l'essai à faire dès que les photos d'Islande sont retrouvées.
