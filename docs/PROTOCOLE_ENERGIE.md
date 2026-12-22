# Protocole de mesure de l'énergie

But : remplacer les suppositions par des chiffres. Sans mesure, optimiser la batterie revient à régler la consommation
d'une voiture sans compteur de carburant.

**Aucune des valeurs ci-dessous n'a encore été mesurée.** Le tableau est à remplir.

## 1. Matériel

- Un testeur USB qui affiche l'énergie cumulée en **Wh** (ou mWh), branché entre la batterie et le Pi. Vérifier que
  le modèle accepte la tension et le courant de l'alimentation du Pi.
- La batterie, le câble et la clé USB de vos nuits réelles.
- Un bouchon sur l'objectif, une pièce à température stable.

Noter l'énergie en Wh, pas en mAh : les mAh dépendent de la tension et ne se comparent pas d'une batterie à l'autre.

## 2. Règles communes

1. *Réglages* : ISO minimum et maximum à 800, pose minimum et maximum à 8 s. Toutes les séries font ainsi le même
   travail.
2. Laisser tourner 10 minutes, noter le compteur, attendre la durée de la série, noter de nouveau.
3. Puissance moyenne (W) = (Wh à la fin, moins Wh au début) / durée en heures.
4. Faire chaque série deux fois. Si les deux valeurs diffèrent de plus de 5 %, en faire une troisième.

## 3. Séries

| N° | Série | Réglage | Durée |
|---|---|---|---|
| 1 | Accueil, Wi-Fi allumé, aucun téléphone connecté | extinction automatique sur *Jamais* | 1 h |
| 2 | Attente de la nuit, Wi-Fi coupé | plage horaire qui commence dans plus d'1 h 30, *Lancer la nuit* (sur Pi 5, moins de 2 h, sinon il s'éteint) | 1 h |
| 3 | Surveillance, photos 12 Mpx | *Aurores seulement* | 2 h |
| 4 | Surveillance, photos réduites | idem, *Photos de surveillance réduites* cochée | 2 h |
| 5 | Capture à la suite | *Toute la nuit*, format RAW | 2 h |
| 6 | Capture immédiate | idem, *Capture immédiate* cochée | 2 h |

## 4. Résultats

| N° | Wh début | Wh fin | Durée (h) | W moyen | Photos | Temps moyen par photo | dont pose |
|---|---|---|---|---|---|---|---|
| 1 | | | | | sans objet | sans objet | sans objet |
| 2 | | | | | sans objet | sans objet | sans objet |
| 3 | | | | | | | |
| 4 | | | | | | | |
| 5 | | | | | | | |
| 6 | | | | | | | |

Les trois dernières colonnes viennent du **bilan de la nuit** sur l'accueil (« Temps moyen par photo : …, dont … de
pose »). Noter aussi le modèle du Pi, la version d'Aurion et la température de la pièce.

Autonomie estimée (h) = énergie utile de la batterie (Wh) / W moyen. Par grand froid, refaire la série 5 dehors.

## 5. Décisions

| Question | Critère proposé | Suite |
|---|---|---|
| Garder les photos de surveillance réduites ? | série 4 inférieure à la série 3 d'au moins 5 %, et détection inchangée | les activer par défaut, sinon retirer l'option |
| Activer la capture immédiate ? | série 6 plus rapide par photo, sans défaut visible sur les RAW | l'activer par défaut |
| Écrire un processus caméra permanent (lot 6) ? | en série 6, le temps hors pose dépasse 30 % du temps par photo | le développer, sinon s'arrêter là |

Ces seuils sont un choix de départ, pas une norme. Le processus permanent garderait la caméra ouverte au lieu de la
rallumer à chaque photo, comme un moteur qu'on laisse tourner entre deux livraisons. Il apporte aussi un risque : une
fuite mémoire ou un blocage y durerait toute la nuit, alors qu'un `rpicam-still` par photo repart de zéro à chaque fois.
C'est pourquoi il n'est pas écrit tant que la mesure ne le demande pas.

## 6. La nuit réelle

Une nuit complète dehors, avec les réglages d'usage et le testeur en place : relever les Wh au départ et au retour, puis
copier le bilan de la nuit et le rapport de *Diagnostics*. C'est elle qui valide l'autonomie annoncée.
