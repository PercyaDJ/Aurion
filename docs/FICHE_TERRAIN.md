# Fiche terrain

À garder sur le téléphone. Tout se fait **sans connexion internet**.

**Page Aurion** : Wi-Fi *Aurion*, puis http://192.168.4.1:8080

**Le réflexe qui règle presque tout** : couper le courant, attendre 10 secondes, rebrancher. Le Wi-Fi revient 5 minutes,
puis la nuit reprend seule dans le même dossier. Aucune photo déjà prise n'est perdue.

## C'est normal

| Ce que tu vois | Pourquoi |
|---|---|
| Pas de Wi-Fi Aurion pendant la nuit | il se coupe 15 secondes après la première photo |
| Aucune lumière pendant la nuit, témoin rouge compris | éteints exprès, pour ne pas éclairer la photo |
| Une photo toutes les 20 secondes, puis à la suite | ciel calme, puis aurore : le rythme suit le ciel |
| Le Wi-Fi revient seul au milieu de la nuit | Aurion a redémarré : il reprend dans les 5 minutes, ne touche à rien |
| Aurion éteint le matin | nuit finie, ou batterie vide : le bilan le dira |

## Chaque soir

1. Clé USB branchée, puis batterie. Le témoin rouge s'allume.
2. Ouvrir la page : l'heure se règle toute seule sur celle du téléphone.
3. Aucun point rouge dans *Prêt pour la nuit ?*, et assez de place sur la clé.
4. Vérifier le cadrage (*Preview*), et le sens de la caméra : couchée ou debout. Le sol doit être en bas de l'image.
5. **Lancer la nuit**. Aurion prend une vraie photo et l'écrit sur la clé. Attendre **« C'est parti »** sur le téléphone, ou le
   **témoin rouge qui clignote** : tu peux partir. Le témoin s'éteint ensuite pour toute la nuit.
6. Rien ne clignote : lire le message sur la page. La nuit n'est pas lancée tant que cette photo n'est pas sur la clé.

Une fois par sortie, après une heure dehors boîtier fermé : revérifier la mise au point sur les étoiles (*Preview*).

## Quelque chose cloche avant de partir

| Ce que tu vois | Ce que tu fais |
|---|---|
| Pas de Wi-Fi Aurion 2 minutes après l'allumage | débrancher, attendre 10 secondes, rebrancher. Encore rien : autre câble, puis carte SD de secours |
| Wi-Fi présent, page absente | taper l'adresse ci-dessus ; couper les données mobiles du téléphone |
| « Clé USB absente » | la rebrancher ; sinon l'autre clé |
| « Clé USB à préparer » | **Préparer la clé**. Attention : cela efface tout son contenu |
| « Place limitée » | mettre l'autre clé, ou supprimer une nuit **déjà sur le SSD et visible sur le NAS** (*Photos*, *Par session*) |
| « Caméra non détectée » | éteindre, rebrancher le câble de la ZWO sur un port **bleu**, rallumer. Encore rien : passer à l'IMX477 |
| « La caméra chauffe » | ouvrir le couvercle ou la sortir. Ne jamais la laisser allumée, fermée, au chaud ou dans le sac |
| « Alimentation trop faible » | câble plus court, autre port de la batterie |
| Mauvaise heure | fermer puis rouvrir la page |
| Mot de passe refusé | sur l'iPad, copier le fichier `aurion-reset-wifi.txt` (gardé d'avance dans *Fichiers*) à la racine de la clé, la remettre, rallumer : le mot de passe redevient `aurora2024` |

## Aurion se débrouille seul

| Panne | Ce qu'il fait |
|---|---|
| Coupure de courant | reprend la nuit 5 minutes après le retour du courant |
| ZWO muette | réinitialise sa liaison USB toutes les 3 photos ratées ; après 30 minutes, redémarre le Raspberry une fois |
| Clé débranchée | réessaie toutes les 30 secondes ; au bout de 30 minutes, s'éteint pour garder la batterie |
| Clé presque pleine | garde la place pour les aurores en RAW, le reste passe en JPEG ; à la toute fin, tout en JPEG |
| Boîtier trop chaud | capteur à 55 °C : une photo par minute ; à 60 °C : s'arrête proprement pour protéger l'objectif |
| Batterie vide | coupure nette : au plus la photo en cours est perdue, les autres restent lisibles |
| Programme bloqué | se relance et reprend la nuit |
| Réglages abîmés | remet ceux du dernier démarrage, mot de passe compris |

## Le matin

1. Attendre l'**heure de fin annoncée le soir** par la page. Avant, un témoin éteint veut dire « je photographie ».
2. Heure passée et **témoin éteint** : retirer la clé pleine, mettre l'autre, refermer. **Témoin allumé** : elle finit d'écrire, attendre.
3. Toujours allumé 10 minutes après la fin prévue, ou clé à retirer avant l'heure : couper le courant, le remettre, ouvrir la page,
   **Éteindre Aurion**, attendre 20 secondes, retirer la clé.
4. Clé sur l'iPad, copier le dossier de la nuit sur le SSD, vérifier qu'une photo s'ouvre **depuis le SSD**.
5. Envoyer la nuit sur le NAS. Supprimer la nuit de la clé **seulement quand elle est sur le SSD et visible sur le NAS**. Pas encore visible : garder la clé telle quelle, l'autre sert ce soir. Recharger la batterie. Le bilan de la nuit s'affiche le soir, sur la page.

## La ZWO est morte : passer à l'IMX477

1. **Éteindre Aurion**, attendre 20 secondes, débrancher la batterie.
2. Débrancher la ZWO du port USB.
3. Brancher la nappe de l'IMX477 des deux côtés, refermer les loquets.
4. Rebrancher la batterie, reprendre le preset « IMX477 », refaire la mise au point.

## Le Raspberry ne démarre plus : carte SD de secours

1. Débrancher la batterie, changer la carte SD, laisser la clé USB en place.
2. Rebrancher, attendre 5 minutes. Les réglages et le mot de passe reviennent depuis la clé.

## À avoir dans le sac

Carte SD de secours déjà essayée, deuxième clé USB, câble USB de rechange, IMX477 avec sa nappe et son objectif. Sur l'iPad : cette fiche et le fichier `aurion-reset-wifi.txt`.
