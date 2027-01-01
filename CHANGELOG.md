# Journal des versions

## 1.23.0

**Aurion Studio, du RAW bruité à labo-photo** (PC Windows ou Linux)
- Une fenêtre en trois étapes : vos photos, où les envoyer, lancer. Avant et après sous un curseur.
- Chaque aurore est fusionnée avec ses voisines, puis nettoyée. Étoiles, branches et rayons gardés, poses courtes inchangées.
- Envoi sur le NAS, dans un projet au choix : la photo propre prend la place de l'original, qui est gardé à part. Chaque
  copie est relue avant tout remplacement. NAS éteint ou arrêt en route : rien n'est recalculé.

**Des étoiles nettes jusqu'aux bords** (Aurion Studio)
- Les étoiles des photos voisines sont superposées en tenant compte de l'objectif, droit ou fisheye. Avant, le nettoyage
  effaçait beaucoup d'étoiles faibles au bord : 12 % restaient visibles, 71 % maintenant (images calculées, ZWO et 7,5 mm).
- Les rayons d'aurore et le paysage ne changent pas. Trop peu d'étoiles : résultat comme avant.
- La focale choisie dans *Réglages photo* est écrite dans les DNG de la ZWO. Sinon, option `--focale`.

**Une liaison USB capricieuse se voit** (ZWO)
- Une pose perdue était déjà refaite aussitôt. Elle est maintenant notée, et le bilan signale un mauvais contact du câble
  quand il y en a beaucoup.

**L'objectif protégé de la chaleur du boîtier**
- Le capteur, juste derrière l'objectif, est lu à chaque photo. À 50 °C l'accueil prévient ; après 5 minutes à 55 °C, une
  photo par minute ; à 60 °C (2 minutes ou 3 photos de suite), la nuit s'arrête proprement et le bilan le dit.
- Une température absente ou impossible n'arrête jamais une nuit. Seuils calculés, réglables dans *Réglages photo*.
- La température du processeur est notée à chaque photo, à côté de celle du capteur.

**Le soir : une vraie photo avant de partir**
- **Lancer la nuit** prend d'abord une photo et l'écrit sur la clé. « C'est parti » s'affiche seulement ensuite, et le témoin
  rouge clignote. Photo noire (bouchon) ou panne : la nuit ne part pas, et la page dit pourquoi.
- Le témoin s'éteint pour la nuit, se rallume pendant l'arrêt, puis s'éteint quand la clé peut être retirée.
- Caméra couchée ou debout (*Preview* ou accueil), gardé d'un soir à l'autre : photos dans le bon sens, pixels du RAW
  inchangés.
- *Réglages photo* : **Revenir aux réglages d'origine** (objectif, lieu, horaires et Wi-Fi gardés).

**Un rythme qui suit le ciel** (*Réglages photo*, **Rythme des photos**)
- Une photo toutes les 20 secondes sans aurore, à la suite dès la première détection et jusqu'à 5 minutes après la dernière.

**Une pose longue du paysage par nuit**
- Un premier plan lumineux pour l'assemblage, pris hors aurore, rangé dans `PREMIER_PLAN/`.

**Bilan de la nuit** : température la plus haute du capteur, signalée au-dessus de 40 °C.

**Objectifs très larges** : focales 3,5 et 7,5 mm ajoutées ; des coins sombres ou noirs ne cachent ni n'inventent une aurore
(images calculées).

**Des aurores nettes dès leur apparition**
- La pose passe à 8 s ou moins **dès la photo qui suit la détection** (4 s pour une aurore forte). Avant, elle descendait
  par petits pas : de 6 à 26 photos pour passer de 30 s à 8 s, selon l'ISO de départ (calcul, pas mesure).
- Au gain maximal, ces photos sont plus sombres d'un coup. C'est voulu : un RAW sombre s'éclaircit, un flou de mouvement
  ne se rattrape pas.
- La pose longue ne revient qu'après 60 secondes de pose sans aurore, puis par petits pas. Une aurore qui pulse garde sa
  pose courte.
- La détection tient compte de cet assombrissement. Sans cela, elle perdait l'aurore au gain maximal juste après avoir
  raccourci la pose. Les photos enregistrées ne changent pas.

**Timelapse régulier** (*Réglages photo*, désactivé par défaut)
- Une photo toutes les 10 à 30 secondes, **de début à début**, toute la nuit. Une photo lente ne décale pas les suivantes.
- La pose est raccourcie pour tenir dans le rythme : 9 s au plus pour une photo toutes les 12 s. Les photos et la vidéo
  viennent des mêmes RAW, et la pose courte pendant les aurores reste active.
- La vérification d'Aurion prévient si la caméra est trop lente pour le rythme choisi.
- La marge de 3 secondes par photo est une hypothèse, à régler après la mesure sur le Pi.

**Aurores mieux reconnues** ([mesures et limites](docs/DETECTION.md))
- Chaque zone du ciel est comparée au reste de la même photo, sur l'axe du vert au magenta. Les nuages orangés par une ville
  ne passent plus pour des aurores rouges.
- Sur de vraies photos du Svalbard (autre caméra) : 29 cadrages avec aurore reconnus sur 29, contre 18 avant ; 1 fausse
  alerte sur 30 ciels sans aurore, contre 19.
- Contrôle sur 194 autres photos de nuit : beaucoup de fausses alertes, l'orange des lampes et le bleu du ciel passaient
  pour du vert. Corrigé. Sur la moitié gardée pour le contrôle : 16 aurores vues sur 17, comme avant, et 8 fausses alertes
  sur 31 ciels étoilés, nuageux ou de Lune, contre 18. La ville reste le point faible (15 sur 23).
- Une heure de vraie aurore filmée reste une seule aurore. Avant : 7 morceaux.
- La pleine Lune ne relève plus le seuil : une aurore pâle est vue sous un ciel plus clair (images composées, pas
  photographiées).
- Nouvelle commande `aurion replay <dossier>` : la détection sur ses propres photos JPEG, sans caméra.

**Darks à la pose des aurores**
- Après une nuit avec aurores, l'accueil lance deux séries de darks à la suite, bouchon en place : une aux réglages du
  ciel calme, une à ceux des aurores. Avant, une seule série à la moyenne des deux, qui ne correspondait à aucune photo.
- Les darks reprennent les réglages les plus fréquents de la nuit au lieu de la moyenne.

**Moins de bruit sur les plus belles photos** (*Photos*, bouton **Réduire le bruit**)
- Aurion combine un RAW avec ceux pris juste avant et après (8 au plus) et enregistre **un RAW en plus** dans `PROPRE/`.
  Les originaux ne sont jamais modifiés.
- Le bruit baisse là où rien ne bouge (paysage, ciel calme), par 3 au mieux avec 9 photos. Un rayon, une étoile ou un
  satellite est repris de la photo choisie : net, avec son bruit d'origine.
- Le contrôle du mouvement est plus strict que dans la première version, qui effaçait la moitié du détail des rayons
  fins et faibles sur un petit capteur (ciel calculé).
- Se lance à la demande, hors de la nuit, sur une photo ou sur les 10 plus belles aurores. Le master dark le plus proche
  est choisi et dosé tout seul. Fonctionne avec toute caméra qui donne des DNG à matrice de Bayer.

**Débruitage poussé sur ordinateur** (commande `aurion-photo`, Windows compris)
- Sur les photos choisies après le tri : elle combine les voisines, puis nettoie aussi ce qui a bougé. Bruit des rayons
  divisé par 4,4, netteté gardée à 98 % (vrais mouvements d'aurore, bruit simulé, grand capteur).
- Donne un DNG en plus dans `DEBRUITE/`, sans modèle appris ni carte graphique. Mode d'emploi, mesures et limites :
  [GUIDE_PHOTO.md](docs/GUIDE_PHOTO.md), levier 4.

**Caméra ZWO : couleurs du RAW**
- L'ASI294MC multiplie d'origine le bleu par 1,9 dans la caméra, même en RAW. Aurion remet le rouge et le bleu à 1.
  Trouvé en faisant tourner le vrai logiciel de ZWO sans caméra (`native/asi/verifier-sdk.sh`).

**Départ automatique refusé sans caméra**
- Si la caméra ne répond pas, la nuit ne part pas, le Wi-Fi reste allumé et l'accueil dit pourquoi. Elle part dès que la
  caméra revient. Avant, seules l'heure et la clé étaient contrôlées.

**Deux clés USB en alternance**
- L'accueil prévient si la place ne suffit pas pour la nuit, même sur une clé qui n'a encore jamais servi : le rythme de la
  dernière nuit est gardé sur la carte SD.
- La durée comparée est celle de la nuit calculée d'après le Soleil, plus celle des heures fixes.
- Chaque nuit copie les réglages sur la clé branchée.
- Une aurore qui dure toute la nuit, ou une ville prise pour une aurore, raccourcit les poses et remplit la clé plus vite.
  Quand il ne reste que 2 heures de JPEG, toutes les photos passent en JPEG au lieu d'arrêter la nuit. Le bilan le dit.

**Fin de la nuit selon la batterie** (*Réglages*, désactivé par défaut)
- Avec « Du crépuscule à l'aube » : arrêt 30 minutes avant le lever du soleil, ou 30 minutes après si l'énergie prévue
  tient dans 90 % de la batterie. L'accueil annonce l'heure d'arrêt.
- L'énergie est calculée (batterie au froid 69 Wh, consommation 7 W) : le Raspberry Pi ne lit pas le niveau d'une batterie
  externe. Les deux valeurs se règlent, à corriger après une vraie nuit.
- Au-dessus de -6° de Soleil le matin : une photo toutes les 30 secondes, et une pose qui peut descendre sous 1 seconde.
- Une coupure après l'heure d'arrêt ne fait plus attendre le soir suivant, Wi-Fi coupé, jusqu'à vider la batterie.

**Départ automatique, mieux nommé**
- La case *Plusieurs nuits (expédition)* s'appelle **Départ automatique**. Même fonction : la nuit démarre seule 5 minutes
  après la dernière utilisation de la page. Rouvrir la page avant garde la main.

**Clé retirée le matin sans téléphone**
- Témoin facultatif : une LED sur la broche 11 (GPIO 17) reste allumée tant qu'Aurion tourne et s'éteint une fois la clé
  démontée. Câblage : [GUIDE_EXPEDITION.md](docs/GUIDE_EXPEDITION.md).

**RAW de la ZWO jamais bouchés**
- Le niveau de noir écrit dans un RAW ne peut plus dépasser les zones les plus sombres de la photo.
- Une étoile saturée ne peut plus changer l'échelle des valeurs, ce qui aurait pu donner un noir quatre fois trop haut, donc
  une photo toute noire. Trouvé en simulation, jamais vu sur une vraie caméra.

**Clé trop petite : les aurores d'abord**
- Quand la clé se remplit, Aurion garde de quoi enregistrer 3 heures d'aurore en RAW (ou la fin de la nuit si elle est plus
  courte). Les photos sans aurore passent alors en JPEG. Avant, la nuit s'arrêtait et une aurore tardive était perdue.
- Aucune photo n'est effacée ni remplacée. Le bilan du matin donne l'heure du changement.

**Préparation de la ZWO ASI294MC** (capteur 4/3", 14 bits)
- Toute la chaîne est testée avec une caméra simulée à ses dimensions : RAW 14 bits, gain, mise au point, câble
  débranché, coupure de courant puis reprise en RAW. **Aucun essai sur une vraie caméra.**
- L'accueil prévient que les couleurs du JPEG sont provisoires pour les capteurs jamais mesurés.
- Fiche, place sur la clé et points à contrôler : [CAMERA_ZWO.md](docs/CAMERA_ZWO.md).

**RAW deux fois plus légers avec une caméra ZWO, sans rien perdre**
- Les DNG sont compressés sans perte : environ 12 Mo au lieu de 23,5 pour l'ASI294MC (ciels calculés). Chaque pixel revient
  à l'identique, contrôlé avec LibRaw. Les RAW de la HQ Camera, écrits par le Raspberry Pi, ne changent pas.

**La clé se lit sur un iPad ou un ordinateur**
- Photos effacées sur la tablette, dossier de la nuit supprimé, clé vidée ou fichiers cachés laissés dessus : la nuit
  suivante démarre et s'enregistre normalement. Quatre cas simulés, à refaire avec un vrai iPad.
- Les RAW de la ZWO portent la date de prise de vue avec son fuseau (`DateTimeOriginal`). Leur description passe avant
  l'image : un site web peut lire la caméra et la date sans charger tout le fichier.

**L'accueil propose « Du crépuscule à l'aube »** dès que le lieu est choisi. Avant, il affichait les heures fixes même
quand la nuit suivait le Soleil, et il fallait passer par *Réglages* pour changer.

**Seule dehors : quatre pannes de plus surmontées**
- Raspberry Pi 4 coupé en pleine nuit : son horloge repart de la dernière heure connue, et non plus du passé. Avant, la nuit
  pouvait finir trop tard ou ne pas reprendre.
- Coupures répétées : la nuit reprend autant de fois qu'il le faut tant qu'elle photographie. Avant : 3 fois en tout.
- Caméra muette pendant 30 minutes : le Raspberry Pi redémarre, une fois par nuit, puis la nuit reprend.
- Réglages abîmés : la copie du dernier démarrage est remise en place, mot de passe Wi-Fi compris.
- Le helper passe en version 7 : la mise à jour se fait par le paquet complet, pas par le fichier seul `aurion-arm64`.

**Caméra IMX283 (20 Mpx, Raspberry Pi 5)** : reconnue, avec sa mise au point, la taille de ses RAW et sa règle des étoiles
filées. `sudo aurion-helper camera imx283` la déclare. Jamais essayée sur une vraie caméra. Mode d'emploi, et retour à
l'IMX477 : [CAMERAS_DE_SECOURS.md](docs/CAMERAS_DE_SECOURS.md).
- Raspberry Pi 5 : les RAW des caméras en nappe sont demandés sans compression avec perte.

**[Fiche terrain](docs/FICHE_TERRAIN.md)** : une page à garder sur le téléphone, sans connexion.

**À faire sur le matériel** : vérifié sur un ciel calculé, jamais sur de vraies aurores. Essai 5 bis de la
[fiche de janvier](docs/ESSAIS_JANVIER_2027.md).

## 1.22.0

**Nouvelle caméra : ZWO ASI585MC** (et les caméras couleur USB de la même marque)
- Branchée en USB, elle est reconnue et prend les photos à la place de la HQ Camera, sans réglage. Aperçu, mise au point,
  nuit, RAW, darks et vérification fonctionnent de la même façon. Mode d'emploi et limites : [CAMERA_ZWO.md](docs/CAMERA_ZWO.md).
- Son logiciel est livré avec Aurion et tourne à part : s'il plante ou se bloque, la nuit continue.
- **Poses enchaînées** : la pose suivante commence pendant qu'Aurion traite la photo précédente. Presque plus de trou entre
  deux images.
- Caméra bloquée : liaison USB réinitialisée après trois photos ratées de suite.
- Câble débranché en pleine nuit : les photos reprennent dès que la caméra répond, et le journal dit quoi vérifier.
- Caméra en panne la nuit (HQ Camera aussi) : les attentes entre les essais commencent à 30 secondes et montent
  jusqu'à 5 minutes. Avant : 5 minutes dès la première.
- La règle NPF (étoiles filées) et la place sur la clé tiennent compte de la caméra branchée.

**Matériel**
- [Liste d'achat complète (HBOM)](docs/HBOM.md) : trois kits avec liens et prix, versions de Raspberry Pi et caméras
  acceptées, assemblage, installation en une commande.
- L'accueil prévient si le Raspberry Pi n'est pas dans la liste, n'a que 1 Go de mémoire, ou si un Pi 5 mal alimenté ne
  donne pas assez de courant à la caméra USB.

**Sécurité**
- Image du banc d'essai : utilisateur sans droits par défaut et contrôle de santé (Trivy DS-0002 et DS-0026).

**À faire sur le matériel** : jamais essayée sur une vraie caméra. Essais 13 à 16 de la
[fiche de janvier](docs/ESSAIS_JANVIER_2027.md).

## 1.21.0

Objectif : une nuit qui survit aux pannes et le dit au réveil, une batterie mieux employée, et deux failles fermées.

**Sécurité**
- Deux moyens de devenir root depuis le compte du service sont fermés (S14 et S15 de
  [l'audit de sécurité](docs/AUDIT_SECURITE.md)) : le programme et la sauvegarde de la version précédente appartiennent
  maintenant à root. Le helper passe en version 6 et refuse d'installer une version antérieure à la 1.21.0.
- **Créer un mot de passe unique** sur l'accueil, puis **Enregistrer l'étiquette** : une image avec le QR code et le mot
  de passe, à coller dans le boîtier.

**Stabilité**
- Clé USB débranchée ou en panne la nuit : Aurion la remonte seul et continue dans le même dossier. Sans clé pendant
  30 minutes, il s'éteint proprement pour garder la batterie.
- Clé abîmée passée en lecture seule par Linux : démontée puis remontée. Défaut trouvé par le nouveau banc d'essai
  virtuel (`tests/banc/`), qui installe Aurion comme sur un Pi et joue pannes, coupures et mises à jour.
- Wi-Fi Aurion qui rate son démarrage : nouvel essai toutes les 30 s jusqu'à la nuit (avant : un seul essai, caméra
  injoignable, et le journal annonçait quand même « Wi-Fi Aurion prêt »).
- Clé USB pleine : l'accueil le dit en rouge et bloque le lancement (avant : la nuit partait puis s'arrêtait aussitôt).
  La durée de capture annoncée ne compte plus la réserve de 5 % qu'Aurion ne remplit jamais.
- Une nuit figée est relancée : jusqu'ici, le programme se déclarait vivant même si la nuit n'avançait plus.
- Ciel saturé (blanc) : l'exposition baisse vraiment. L'analyse ignorait les pixels saturés et pouvait rester bloquée
  sur une image toute blanche.
- **Bilan de la nuit** sur l'accueil : nombre de photos, et ce qui n'a pas marché.
- L'extinction est retentée si elle échoue.

**Énergie**
- *Aurores seulement* : retour en surveillance 45 minutes après la dernière aurore (réglable).
- Aurion s'éteint après 1 heure sans utilisation, hors nuit (réglable). **Nouveau comportement par défaut** : choisir
  *Jamais* dans *Réglages rapides*, *Économie de batterie*, pour garder l'ancien.
- La première photo suit la confirmation de l'aurore, sans attendre une minute de plus.
- Photos de surveillance réduites : option expérimentale des *Réglages experts*, désactivée, gain à mesurer.

**À faire sur le matériel** : rien de cette version n'a encore tourné sur un Pi. Liste des essais :
[mi-janvier 2027](docs/ESSAIS_JANVIER_2027.md). [Protocole de mesure de l'énergie](docs/PROTOCOLE_ENERGIE.md) à suivre avec un
testeur USB ; le processus caméra permanent attend ses résultats.

## 1.20.3

Objectif : corriger les vulnérabilités relevées par Lysbor dans l'image de la carte SD (plan du 21/12/2026). Rien ne
change à l'usage.

- Image : **sudo 1.9.16p2-3+deb13u8** (DSA-6727-1 ; CVE-2026-149763, CVE-2026-150135, CVE-2026-155025,
  CVE-2026-155918). La fabrication de l'image échoue si une version plus ancienne reste installée.
- **À vérifier après la publication** : nouveau SBOM et nouvelle analyse Lysbor de l'image.

## 1.20.2

Objectif : corriger les vulnérabilités relevées par Lysbor dans l'image de la carte SD (plan du 19/12/2026). Rien ne
change à l'usage.

- Image : **shadow 1:4.17.5-0+deb13u1** (`login.defs`, `passwd` ; DSA-6714-1, CVE-2026-150246). La fabrication de
  l'image échoue si une version plus ancienne reste installée.
- Image : **libcryptsetup12** et **less** retirés. Debian n'a pas encore de correctif (CVE-2026-154191 à
  CVE-2026-154198, CVE-2026-145754) ; aucun paquet de l'image n'en dépend, et Aurion n'ouvre pas de volume chiffré ni
  de pager. En maintenance par SSH, `less` n'est plus disponible pour lire les journaux.
- **À vérifier après la publication** : nouveau SBOM et nouvelle analyse Lysbor de l'image.

## 1.20.1

Objectif : corriger les vulnérabilités relevées par Lysbor dans l'application et dans l'image de la carte SD (plans
des 04/12 et 09/12/2026). Rien ne change à l'usage.

- Application : **serde_json 1.0.157** (RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659). La plus utile pour
  Aurion : un JSON malveillant envoyé à l'interface web ne peut plus épuiser la pile du programme.
- Image : **openssl 3.5.10-1~deb13u1** (DSA-6682-1, 13 CVE) et **dbus 1.16.6-0+deb13u1** (DSA-6692-1, 6 CVE). La
  fabrication de l'image échoue si une version plus ancienne reste installée.
- Scripts d'étude (`docs/etudes/`) : plus d'appel à `exec()`, les fonctions sont importées.
- **À vérifier après la publication** : nouveau SBOM et nouvelle analyse Lysbor de l'image et de l'application.

## 1.20.0

Objectif : des aurores rapides nettes sans perdre le ciel profond hors aurore, et une nuit qui commence dès le
crépuscule sans figer une exposition de crépuscule (lot 5b de [l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Priorité aurore** (*Réglages photo*, cochée par défaut) : tant qu'une aurore est détectée, la pose descend vers
  8 s, et jusqu'à 4 s pour une aurore forte (deux fois le seuil de déclenchement). Le gain monte pour compenser, au
  plus jusqu'au gain analogique maximal (ISO 2200) : la luminosité de l'image ne change pas tant que le gain suffit.
  Exemple : de 30 s à ISO 400 vers 8 s à ISO 1500 en 6 images.
- **Pas de saut dans le timelapse** : la pose change d'au plus 1/3 IL par image. Quand le gain est déjà au maximum,
  l'image ne s'assombrit pas plus vite que la limite habituelle de la nuit (5 % par image par défaut). La pose ne
  descend alors que de 5 % par image.
- **Retour progressif** : quand l'aurore n'est plus détectée, avec la même hystérésis que la détection, la pose
  remonte de 1/3 IL par image jusqu'à la pose longue, et le gain redescend.
- **Pose longue bornée par la règle NPF** de l'objectif choisi : avec le 6 mm f/1.2, la pose ne dépasse plus 15 s
  même si la pose maximale réglée est de 30 s. Avec le 2,7 mm f/2.5 et la pose maximale de 30 s, rien ne change.
- **Avec le verrou d'exposition**, la priorité aurore est sans effet : le verrou garde une exposition fixe toute la
  nuit, comme avant.
- **Pendant la nuit**, l'accueil affiche quand la pose est raccourcie, puis le retour vers la pose longue. Les raisons
  sont écrites dans `session.log`, et le plafond de pose dans `event.jsonl` (`shutter_ceiling_us`,
  `shutter_ceiling_target_us`).
- **Commencer dès le crépuscule nautique** (*Réglages*, avec « Du crépuscule à l'aube » et un lieu choisi) : la nuit
  démarre quand le Soleil passe sous -6°, au lieu de -12°. La fin reste à -12°.
- **Rampe crépusculaire**, dès qu'un lieu est choisi : tant que le Soleil est au-dessus de -15°, l'exposition suit
  la baisse de lumière sans lissage, au plus 15 % par image (limites de la surveillance). Le verrou d'exposition
  attend que le Soleil passe sous -15°. Sans lieu choisi, rien ne change. Indiqué dans `event.jsonl`
  (`twilight_ramp`).
- **Pixels chauds dans la vérification** (accueil) : bouchon mis et case cochée, la vérification prend un RAW de 2 s au
  gain maximal et compte les pixels chauds, avec la règle de la carte des pixels chauds du master dark. Sans la case,
  l'étape est sautée, sans avertissement. Un rappel demande ensuite de retirer le bouchon.
- **Réglages** : deux nouveaux champs, `exposure.aurora_priority` et `time_range.nautical_start`. Les anciens
  fichiers restent lisibles. Aux valeurs par défaut, ces champs ne sont pas écrits : le fichier garde son format.
- **À valider sur le matériel** : seuil de score qui déclenche la priorité aurore sur de vraies aurores, rendu du
  timelapse, comportement au crépuscule, nombre réel de pixels chauds.

## 1.19.0

Objectif : une installation plus sûre du carton à la première nuit, avec une mise au point guidée, l'horizon et
l'objectif choisis d'un geste, et le Wi-Fi rejoint par QR code (lot 5 de
[l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Mise au point guidée** (*Cadrage*, **Démarrer la mise au point**) : la caméra photographie le centre du ciel
  (20 % x 20 % du capteur, pose de 2 s au gain 16) toutes les quelques secondes et affiche la taille des étoiles en
  pixels (demi-largeur de flux médiane) avec une barre « meilleur jusqu'ici ». Plus le chiffre est petit, plus c'est
  net. Les étoiles floues sont mesurées aussi, et les blocs JPEG d'un ciel sombre ne sont pas pris pour des étoiles.
  Coût mesuré par `aurion bench` : 9,5 ms par prise sur un PC, à mesurer sur Pi. La valeur d'une bonne mise au point
  avec l'objectif 2,7 mm reste à mesurer sur le matériel.
- **Toucher l'horizon** sur l'aperçu : la zone ciel analysée est calculée et enregistrée (entre 50 et 99 % du haut
  de l'image). Le réglage expert reste disponible et montre la même valeur.
- **Aperçu réduit** : le téléphone reçoit une copie de 1280 px de large (environ 0,2 Mo au lieu de 5,7 Mo sur
  l'image de test de `aurion bench`). La **Loupe** montre l'image complète, chargée seulement à la demande.
- **Objectif** (*Réglages photo*) : focale et ouverture choisies dans la liste du README. La pose maximale avant que
  les étoiles filent suit maintenant la règle NPF de Frédéric Michaud, (35 x ouverture + 30 x pixel) / focale, à la
  place de la règle des 500. Exemples : 50 s avec le 2,7 mm f/2.5, 15 s avec le 6 mm f/1.2. Ouverture non indiquée :
  f/2.5 supposée.
- **Wi-Fi par QR code** : le guide de démarrage montre le QR code du réseau d'usine, à viser avec l'appareil photo du
  téléphone. Après un changement de mot de passe, l'accueil et les réglages experts proposent le QR code du nouveau
  réseau, pour un second téléphone. Il contient le mot de passe : il ne s'affiche que sur demande, et le serveur ne
  renvoie jamais le mot de passe enregistré. Le QR code est fait sur le Raspberry Pi, sans internet.
- **Caméra reconnue** : le nom du capteur est lu dans la liste des caméras. Une autre caméra que la HQ Camera
  (IMX477) donne un point orange, car gain, taille des RAW, pose maximale et autonomie sont calculés pour elle.
- **Erreurs de la caméra en clair** : aucune caméra, caméra occupée, caméra qui ne répond plus, mémoire
  insuffisante, logiciel absent. Chaque message dit quoi faire et garde le message d'origine entre parenthèses
  (aperçu, darks, vérification, mise au point, nuit). Les textes reconnus viennent du code de rpicam-apps et de
  libcamera ; leur forme exacte sur Raspberry Pi OS reste à vérifier.
- **Vérification plus juste** : elle prend aussi une photo à la pose maximale de la nuit, avec le RAW si le format en
  écrit un, et annonce la cadence réelle (photos par heure). Cette mesure remplace l'hypothèse de 2 s de surplus par
  photo dans la place annoncée sur la clé. Elle indique aussi le gain analogique maximal de la caméra quand celle-ci
  le rapporte, et le nom du capteur. La vérification dure donc plus longtemps : la pose maximale et la prise de vue
  en plus (jusqu'à environ trois fois la pose selon l'audit, à mesurer).
- **Parcours compté** : 14 actions du carton à la première nuit (détail dans le
  [guide de démarrage](docs/GUIDE_DEMARRAGE.md)), avec un mot de passe tapé au lieu de deux et une mise au point
  guidée. L'objectif de 12 actions demande encore l'installation complète dans l'image et un mot de passe propre à
  chaque caméra.
- **Restent à faire** : programme d'exposition « priorité aurore » (pose plafonnée tant qu'une aurore est vue) et
  rampe crépusculaire.
- **Dépendance** : `qrcode` 0.15 (MIT ou Apache-2.0), sans autre dépendance.

## 1.18.0

Objectif : une détection qui ne manque plus les aurores faibles sur l'horizon, qui ne se déclenche plus au
crépuscule, et dont chaque nuit laisse de quoi mesurer sa justesse (lot 3a de
[l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Aurores faibles sur l'horizon détectées** : le ciel est découpé en 192 cases. Le score mesure les cases plus
  colorées que le fond du ciel, au lieu de faire la moyenne sur tout le ciel, partie noire comprise. Exemple : une
  bande verte faible sur le bas du ciel (20 % de la zone analysée) obtenait un score de 0,27, sous le seuil. Elle
  obtient maintenant 1,33 et déclenche.
- **Fond du ciel retiré** : une légère teinte uniforme (pollution lumineuse, lueur du ciel) est mesurée sur le quart
  le moins coloré du ciel, puis retirée de chaque case. Une aurore qui couvre tout le ciel est toujours vue. Le
  contrôle d'étalement compte les cases en excès par rapport à ce fond, et non plus un seuil fixe.
- **Lieu de la caméra** (*Réglages*, choisi une fois) : liste de sites d'aurores, ou latitude et longitude. La
  position du téléphone n'est pas utilisable sur le Wi-Fi Aurion, faute de HTTPS. L'accueil affiche le ciel du
  soir : heures de ciel noir et Lune (durée levée, part éclairée).
- **Pas de fausse aurore au crépuscule** (une fois le lieu choisi) : quand le Soleil est au-dessus de -6°, la détection est suspendue. Entre
  -6° et -12°, il faut une aurore deux fois plus forte. Un ciel violet de crépuscule ne lance plus la capture en
  mode *Aurores seulement*.
- **Lune** : quand la Lune est levée, les seuils sont relevés selon la part éclairée (jusqu'à 1,5 fois à la pleine
  Lune). Les taches blanches saturées (la Lune et son halo, les lampadaires) sont masquées. La raison de chaque
  porte est écrite dans `session.log` et affichée sur l'accueil pendant la nuit.
- **Du crépuscule à l'aube** (case à cocher dans *Réglages*) : la plage horaire se calcule chaque soir d'après le
  lieu (Soleil sous -12°). Les heures réglées servent de secours quand le lieu n'est pas choisi, ou quand le ciel ne
  devient pas assez noir (été aux hautes latitudes).
- **Début de l'aurore gardé en mode *Aurores seulement*** : les 3 dernières images de surveillance restent en
  mémoire, environ 13 Mo avec des JPEG de 4 Mo (taille type, à mesurer). À la confirmation, elles sont écrites sur
  la clé en JPEG, numérotées avant la première image de capture. Avant, les 2 à 3 premières minutes de l'aurore
  étaient perdues. Le nombre d'images se règle dans la configuration (`pretrigger_frames`, de 0 à 10).
- **Vignettes de surveillance** : une par minute environ, dans `sessions/<nuit>/watch/`, avec leur score, la part de
  ciel en excès, le fond, et les hauteurs du Soleil et de la Lune dans `event.jsonl`. Elles sont la matière du futur
  jeu de données. Place prévue : environ 1 Mo par heure de surveillance, à mesurer sur une vraie nuit.
- **Étiquetage dans *Photos*** : dans l'image agrandie, un bouton par étiquette (Aurore, Pas d'aurore, Nuages, Lune,
  Lumière parasite). Un appui enregistre l'étiquette et passe à l'image suivante. Les étiquettes vont dans
  `sessions/<nuit>/labels.csv`, sont incluses dans le ZIP de la nuit, et un second appui retire l'étiquette.
- **Éphémérides sans dépendance** : position du Soleil et de la Lune par les formules de faible précision de
  l'*Astronomical Almanac*, vérifiées sur les exemples du livre de Meeus (écart de 0,006° pour le Soleil, de 0,1°
  pour la Lune).
- **Dépendances** : `tower` et `tower-http`, déclarées dans `Cargo.toml` mais jamais utilisées par le code, sont
  retirées. Rien ne change à l'usage.
- **Seuils à valider sur de vraies nuits** : score de surface, facteurs du crépuscule et de la Lune, taille réelle
  des vignettes.

## 1.17.0

Objectif : des étoiles ponctuelles dans le JPEG empilé, grâce au recalage des images sur les étoiles, et un RAW plus
facile à exploiter (binning, script Siril par nuit) (lot 2b de [l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Empilement recalé sur les étoiles** (`_STACKn.jpg`, toujours désactivé par défaut) : chaque image est tournée pour
  se superposer à la première de la pile avant d'être moyennée. Avant, la rotation du ciel filait les étoiles sur une
  trentaine de pixels au plus (8 poses de 30 s avec l'objectif 2,7 mm). Seule la zone ciel (réglage *Zone analysée*)
  est tournée, le sol reste en place. Les bords qui sortent du champ ne comptent pas dans la moyenne.
- **Recalage expliqué dans `session.log`** : pour chaque image, la rotation trouvée, le nombre d'étoiles appariées et
  l'écart restant, ou la raison pour laquelle l'image est ignorée (moins de 8 étoiles, étoiles non appariées, écart
  trop grand). Une pile sans étoiles sur sa première image (nuages, Lune, crépuscule) est faite sans recalage, comme
  avant. Une pile se ferme toujours après N images, avec celles qui ont pu être recalées.
- **Limites** : l'aurore elle-même n'est pas recalée (une aurore rapide reste floue) et la distorsion du fisheye
  limite la durée d'une pile. Détails dans le [guide photo](docs/GUIDE_PHOTO.md), levier 4. Nombre d'étoiles trouvées
  et écarts à mesurer sur une vraie nuit.
- **Mémoire de l'empilement** : environ 380 Mo en pleine résolution (370 Mo avant), pour compter les images de chaque
  pixel.
- **Aperçu des DNG dans la galerie** : un DNG sans miniature de capture (copié sur la clé, par exemple) a maintenant un
  aperçu, calculé par binning du RAW sans dématriçage (couleurs brutes du capteur). Avant, il n'en avait aucun.
- **Script Siril par nuit** : une nuit avec des RAW laisse `sessions/<nuit>/calibrer.ssf`, qui convertit les DNG et
  les calibre avec le master dark aux mêmes ISO, pose et température. Lancement : voir le guide photo. À valider dans
  Siril avec de vraies nuits.
- **`aurion bench`** mesure aussi la détection des étoiles, l'appariement, la rotation d'une image pleine résolution
  et le binning d'un DNG.

## 1.16.0

Objectif : exploiter le RAW 12 bits au lieu du seul JPEG, avec la vraie température du capteur, un master dark prêt
pour Siril et un empilement qui moyenne la lumière (lot 2 de [l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Réglages réellement appliqués** : chaque photo de la nuit, de la série de darks et de la vérification demande ses
  métadonnées à la caméra. Pose appliquée, gain analogique, gain numérique et température du capteur sont écrits dans
  `event.jsonl` (champs `exposure_applied_us`, `analogue_gain`, `digital_gain`, `sensor_temp_c`) quand la caméra les
  donne. Clés à confirmer sur le matériel.
- **Rappel des darks** : il utilise la température du capteur au lieu de celle du processeur, qui reste la solution de
  repli. L'accueil indique laquelle est affichée (*capteur* ou *processeur*).
- **Master dark** : à la fin d'une série de darks réussie, Aurion calcule la médiane pixel à pixel des DNG et l'écrit
  en FITS 16 bits dans `darks/master/` (`master_dark_ISO800_5.0s_T35.fits` : ISO, pose, température du capteur
  arrondie à 5 °C), avec ISO, pose, température, date UTC et matrice de Bayer dans l'en-tête. Le calcul se fait par
  bandes de lignes, sans charger les fichiers entiers, et sa progression s'affiche sur l'accueil et la page *Cadrage*.
  Les DNG d'origine ne sont jamais modifiés. Utilisation dans Siril : voir le [guide photo](docs/GUIDE_PHOTO.md).
- **Carte des pixels chauds** : un fichier texte documenté accompagne chaque master dark (pixels au-dessus de la
  médiane + 6 fois l'écart absolu médian, seuil réglable par l'API).
- **Empilement JPEG** (`_STACKn.jpg`, désactivé par défaut) : moyenne en lumière linéaire et non plus sur les valeurs
  JPEG, avec un rejet à 2,5 écarts types qui ne retire que les valeurs vraiment aberrantes (avions, satellites). Avant,
  la plus haute et la plus basse valeur de chaque pixel étaient toujours jetées : sur 4 images, il n'en restait que 2.
  Il demande plus de mémoire : 10 octets par valeur de couleur, soit environ 370 Mo en pleine résolution au lieu
  d'environ 150 Mo. Pas encore de recalage sur les étoiles (lot 2b).
- **Vérification d'Aurion** : elle affiche la température du capteur et les gains lus dans les métadonnées, et vérifie
  qu'Aurion sait lire le RAW de la caméra (taille, bits, matrice de Bayer, niveaux de noir et de blanc).
- **`aurion bench`** mesure aussi le temps de calcul d'un master dark de 10 images pleine résolution.

## 1.15.0

Objectif : que chaque nuit soit bien exposée dès la première image et que la détection tienne compte de l'intensité
réelle de l'aurore (lot 1 de [l'audit de novembre 2026](docs/AUDIT_AMELIORATIONS.md)).

- **Exposition de début de nuit** : la calibration part du milieu de la plage de réglages, comme l'aperçu, et corrige
  directement vers la cible en 6 images au plus, avec arrêt dès qu'elle est atteinte. Avant, elle partait d'ISO 100 et
  1 s et ne montait que de 15 % par image puis de 3 % : la première partie de la nuit (de l'ordre de 100 à 150 images)
  était sous-exposée.
- **Verrou d'exposition** (*Réglages avancés*) : il ne fige l'exposition qu'une fois la cible atteinte. Avant, il
  figeait la fin de la calibration, sous-exposée, pour toute la nuit.
- **Correction plus juste** : l'aperçu et la calibration calculent la lumière à ajouter en valeurs linéaires et non
  sur l'image JPEG corrigée du gamma. Un ciel deux fois trop sombre en apparence demande environ 3,5 fois plus de
  lumière, pas 2 : l'aperçu converge en moins de prises.
- **Gain plafonné au maximum analogique du capteur** (ISO 2200 pour la HQ Camera, valeur à confirmer sur le matériel) :
  au-delà, le gain numérique éclaircissait l'image mesurée mais pas le RAW, qui restait sous-exposé.
- **Détection** :
  - le score d'aurore est continu : une aurore nette le dépasse 1, une aurore qui faiblit reste entre le seuil de
    maintien et 1, et l'hystérésis la garde vraiment (avant, le score valait 0 ou plus de 1 et le seuil de maintien
    n'avait aucun effet) ;
  - la confiance va de 0 (au seuil de maintien) à 1 (au double du seuil de déclenchement) ; elle valait toujours 1 ;
  - le contrôle d'étalement utilise la couleur dominante : il testait la luminosité du vert et bloquait les aurores
    rouges.
- **Vignette d'analyse** en qualité 90 au lieu de 70 : moins d'artefacts de compression sur les couleurs mesurées.
- **Réglages avancés** : *Seuil variation temporelle* et *Pas EV maximum* sont retirés, ils n'étaient utilisés nulle
  part. Les valeurs déjà enregistrées restent lues sans erreur.
- Documentation : audit d'amélioration complet avec études des capteurs, de l'optique, de la détection et de la
  triangulation de l'altitude des aurores ([docs/AUDIT_AMELIORATIONS.md](docs/AUDIT_AMELIORATIONS.md)).

## 1.14.0

Objectif : brancher, ouvrir la page, et savoir tout de suite que la caméra est opérationnelle, sans protocole de test
à suivre à la main.

- **Vérification d'Aurion** : à la première ouverture de l'accueil, une vérification complète se lance seule (environ
  une minute). Elle prend une vraie photo pleine résolution avec son RAW, l'enregistre sur la clé USB puis la relit, et
  contrôle la mémoire libre, l'heure et l'alimentation. Résultat : **Prêt**, **Prêt, avec conseils** ou **À corriger**,
  chaque problème avec quoi faire. Elle se relance depuis l'accueil ou *Diagnostics*, jamais pendant une nuit.
- **Test de rallumage** (Raspberry Pi 5, *Diagnostics*) : Aurion s'éteint et doit se rallumer seul 3 minutes plus tard
  par son horloge. Le verdict s'affiche à la reconnexion. Fait sur batterie, il vérifie aussi qu'elle reste allumée
  quand le Pi dort. Remplace deux essais de 2 h 30 du protocole de test du Pi 5.
- **Rapport** (*Diagnostics*, *Télécharger le rapport*) : un fichier texte avec les versions, les vérifications, le
  dernier test de rallumage et le journal, à envoyer en cas de souci.

## 1.13.9

Objectif : quitter chrono, bibliothèque de dates qui n'est plus maintenue (RUSTSEC-2026-0543, plan Lysbor du 23/11/2026).

- Application : **jiff 1.0.2** remplace chrono pour toutes les dates et heures.
- Rien ne change pour l'utilisateur : réglages déjà enregistrés sur les cartes SD, noms des images et des dossiers de
  nuit, heures affichées, plage horaire, minuteur, reprise après coupure et réveil automatique se comportent comme avant.
- Seule différence voulue : une heure répétée au passage à l'heure d'hiver (02:30 le dernier dimanche d'octobre) est
  désormais la première des deux, comme prévu. chrono prenait la seconde.
- Changer le fuseau horaire depuis le téléphone s'applique tout de suite au programme de la nuit.
- Un test de contrat (écrit avant la migration, sur l'ancienne bibliothèque) garantit ces points, y compris aux
  changements d'heure à Paris.

## 1.13.8

Objectif : corriger les vulnérabilités des plans Lysbor du 23/11/2026 (application et image carte SD).

- Application (dépendances de test uniquement) : **cookie 0.18.3** (RUSTSEC-2026-0594), **url 2.5.9** (RUSTSEC-2026-0592).
- Image carte SD, correctifs Debian imposés à la fabrication :
  - **krb5 1.21.3-5+deb13u2** (18 CVE) ;
  - **rsync 3.5.0+ds1-0+deb13u2** (CVE-2026-119741) ;
  - **sudo 1.9.16p2-3+deb13u5** (CVE-2026-96512) ;
  - **parted 3.6-5+deb13u1** (CVE-2026-89085, CVE-2026-89088) ;
  - **nghttp2 1.64.0-1.1+deb13u2** (CVE-2026-58055).
- dpkg et libyaml, failles sans correctif : code absent de l'image pour dpkg, YAML local uniquement pour libyaml.
  Décisions enregistrées dans Lysbor par la CI.
- Caméras déjà installées : ces correctifs du système n'arrivent qu'en regravant la carte SD avec cette image.

## 1.13.7

Objectif : corriger les vulnérabilités des plans Lysbor du 08/11/2026 (application et image carte SD).

- Application : **hyper 1.12** (serveur HTTP) ; `pin-utils`, qui n'était plus maintenu (RUSTSEC-2026-0441), disparaît.
- Image carte SD : **zlib 1:1.3.dfsg+really1.3.1-1+deb13u1** (CVE-2026-85091, CVE-2026-76844, CVE-2026-27171). La
  fabrication échoue si `zlib1g` reste dessous.
- dbus (CVE-2026-120749, sans correctif) : ne concerne que les systèmes où un outil de surveillance du bus tourne, jamais
  la caméra. Décision enregistrée dans Lysbor par la CI.

## 1.13.6

Objectif : que le Raspberry Pi démarre réellement le noyau le plus récent.

- **Noyau à jour au démarrage** : jusqu'ici, la fabrication de l'image installait les nouveaux noyaux Raspberry Pi
  mais laissait sur la partition de démarrage celui de l'image de base. Le Pi démarre désormais le noyau le plus
  récent (6.18.60 au 06/11/2026), et l'ancien est retiré de l'image.
- La fabrication échoue si la partition de démarrage ne contient pas le noyau installé ou si ses modules manquent :
  une image qui démarrerait sans Wi-Fi n'est jamais publiée.
- Rien ne change pour l'utilisateur : graver l'image et allumer, comme avant.

## 1.13.5

Objectif : republier l'image carte SD avec le correctif de sécurité d'apt, sans changement de l'application.

- **apt 3.0.4** dans l'image (CVE-2026-109518, plan Lysbor du 06/11/2026). La fabrication échoue si `apt`, `apt-utils`
  ou `libapt-pkg7.0` restent dessous.
- Caméras déjà installées : ce correctif du système n'arrive qu'en regravant la carte SD avec cette image.

## 1.13.4

Objectif : republier l'image carte SD avec le correctif de sécurité de vim, sans changement de l'application.

- **vim 2:9.1.1230-2+deb13u1** dans l'image (40 CVE, plan Lysbor du 03/11/2026). vim-tiny n'est que l'éditeur de
  maintenance, jamais lancé par Aurion. La fabrication échoue si `vim-tiny` ou `vim-common` restent dessous.
- Caméras déjà installées : ce correctif du système n'arrive qu'en regravant la carte SD avec cette image.

## 1.13.3

Objectif : corriger les vulnérabilités des plans Lysbor du 27/10/2026 (application et image carte SD).

- **tokio 1.51.6** dans l'application (RUSTSEC-2026-0386).
- **Mises à jour depuis GitHub limitées à HTTP(S)** : curl refuse tout autre protocole (rtmp, file, ftp…), même
  après une redirection.
- Image carte SD :
  - **brotli 1.1.0-2+deb13u1** (CVE-2026-111497, faille activement exploitée) et **expat 2.9.0-1~deb13u1**
    (6 CVE). La fabrication échoue si l'un des deux reste en dessous.
  - **udisks2 retiré** (gestion de disques de bureau, inutile à la caméra), et avec lui libblockdev, dont une faille
    n'a pas de correctif (CVE-2026-111581).
  - libtirpc et rtmpdump, failles sans correctif : code non atteignable dans l'image (aucun service RPC, RTMP refusé
    par curl). Décisions dans `config/lysbor-decisions.json`.
- Caméras déjà installées : l'application arrive par le téléphone ; les correctifs du système, en regravant la carte
  SD avec cette image.

## 1.13.2

Objectif : republier l'image carte SD avec les correctifs de sécurité du système, sans changement de l'application.

- **curl 8.14.1-2+deb13u7** dans l'image (CVE-2026-8927, CVE-2026-8924, CVE-2026-8286, CVE-2026-92392, plan Lysbor du
  14/10/2026). La fabrication échoue si `curl`, `libcurl4t64` ou `libcurl3t64-gnutls` restent sous cette version.
- **Module SASL DIGEST-MD5 retiré** (`libsasl2-modules`) : faille sans correctif Debian (CVE-2026-107161) dans un code
  qu'aucun programme de la caméra n'utilise. La fabrication échoue si le module reste.
- Caméras déjà installées : ces correctifs du système n'arrivent qu'en regravant la carte SD avec cette image.
- Publication : les décisions de risque de `config/lysbor-decisions.json` sont enregistrées dans Lysbor par la CI,
  juste après l'envoi du SBOM de l'image (workflows Release et Lysbor). Plus de manipulation de clé API à la main.

## 1.13.1

Objectif : republier l'image carte SD avec les correctifs de sécurité du système, sans changement de l'application.

- **libpng 1.6.48-1+deb13u6** dans l'image (CVE-2026-46675, plan Lysbor du 03/10/2026, toujours ouvert le 06/10/2026
  car l'image 1.13.0 n'avait pas été refabriquée). La fabrication échoue si `libpng16-16t64` reste sous cette version.
- **avahi durci** (seul démon exposé au Wi-Fi Aurion avec des failles de déni de service sans correctif) : relancé en
  2 s s'il plante, DNS-SD étendu désactivé (inutile pour `aurion.local`).
- Décisions Lysbor par paquet source (`config/lysbor-decisions.json`) appliquées par `scripts/lysbor-decisions.py`.
- Caméras déjà en 1.13.0 : la mise à jour depuis le téléphone n'apporte que le programme, identique ; les paquets du
  système ne sont corrigés qu'en regravant la carte SD avec cette image.

## 1.13.0

Objectif : chaque nouvelle fonctionnalité d'Aurion arrive par le téléphone, boîtier fermé, même quand elle touche au
système de la caméra.

- **Paquet de mise à jour complet** : la mise à jour depuis GitHub installe `aurion-update.tar.gz`, qui contient le
  programme **et** ses fichiers système : `aurion-helper` (le seul programme lancé en root), les services systemd, la
  règle de la clé USB, les clés de signature. Avant, seul le programme changeait et un nouveau helper demandait de
  regraver la carte SD.
- **Signature revérifiée en root** : le helper contrôle de nouveau la signature du paquet avec ses propres copies des
  clés, avant d'installer quoi que ce soit.
- **Retour arrière complet** : les fichiers remplacés sont sauvegardés avant l'installation. Une version qui ne démarre
  pas, ou dont le **Wi-Fi Aurion ne démarre pas**, est retirée seule, programme et fichiers système ensemble, et
  *Diagnostics* en donne la raison. Le retour est lancé par le helper sauvegardé : un helper cassé ne peut pas
  l'empêcher. Le bouton *Revenir à la version précédente* remet aussi l'ensemble.
- **Téléchargement qui reprend** : une coupure du partage de connexion de quelques minutes ne fait plus échouer la
  mise à jour ; le téléchargement reprend là où il s'était arrêté.
- **Fenêtre de résultat** : après la mise à jour, la caméra remet son Wi-Fi Aurion ; à la reconnexion du téléphone,
  une fenêtre indique « Mise à jour validée » (après 3 minutes de fonctionnement) ou le retour à la version précédente
  et sa raison, avec le nombre d'avertissements et d'erreurs non bloquants. Pendant les 3 minutes d'essai, un bandeau
  l'annonce et la page se met à jour seule.
- **Journal de mise à jour** : un fichier par mise à jour (carte SD et clé USB), une ligne par étape (`OK`,
  `AVERTISSEMENT`, `ERREUR`), lisible et téléchargeable dans *Diagnostics*.
- **Accès depuis n'importe quel téléphone ou tablette** : l'image nomme le Pi « aurion » (il s'appelait
  « raspberrypi ») et l'annonce sur le réseau. `http://aurion.local` répond sur le Wi-Fi Aurion, le partage de
  connexion du téléphone ou le Wi-Fi de la maison, sans `:8080` : iPhone, iPad, Android 12 et plus. *Diagnostics*
  affiche aussi l'adresse IP du moment.
- Les réglages sont copiés sur la clé USB juste avant chaque mise à jour.
- Une mise à jour ne réinitialise jamais les réglages ni le mot de passe Wi-Fi : une version qui refuserait la
  configuration en place est annulée.
- Décision de sécurité : les paquets du système (Raspberry Pi OS) ne sont plus mis à jour boîtier fermé, la caméra ne
  rejoignant jamais Internet d'elle-même ; chaque nouvelle image les corrige (registre dans `AUDIT_SECURITE.md`).
- **Passage à la 1.13.0** : une caméra en 1.12 (helper version 4) reçoit le programme seul ; il faut regraver une fois
  la carte SD avec l'image 1.13.0 pour que les mises à jour suivantes installent le paquet complet.

### CI et publication
- CI plus rapide, mêmes contrôles : le test de l'installeur réutilise le programme compilé par les tests (il
  recompilait toutes les dépendances, environ 70 s) ; les tests sont compilés légèrement optimisés et sans
  informations de débogage (simulations de nuit environ 3 fois plus rapides) ; l'empaquetage et l'image ne sont
  refaits que si un fichier qui les compose change.
- Une PR qui modifie le code sans monter la version l'annonce dans la CI : à la fusion, rien ne serait publié ni
  envoyé à ARBOR.
- ARBOR : une clé d'envoi absente fait échouer le workflow Release (au lieu d'un simple avertissement).

### Sécurité de l'image
- Plan ARBOR du 30/09/2026 (image 1.12.1) : les 13 CVE openssl signalées sans correctif (dont CVE-2026-84782,
  CVSS 8.2) sont corrigées par Debian en 3.5.7-1~deb13u3, la version déjà présente dans l'image (avis OSV mis à
  jour le 30/09/2026). Aucune montée de version nécessaire : faux positif ARBOR, à relancer.
- La fabrication de l'image échoue si libssl3t64, openssl ou openssl-provider-legacy restent sous
  3.5.7-1~deb13u3 : une image publiée ne peut plus revenir sur une version vulnérable.

## 1.12.1

Objectif : une mise à jour ratée ne rend jamais la caméra inutilisable, boîtier fermé.

- **Retour arrière automatique** : une nouvelle version démarre « à l'essai ». Si elle ne démarre pas (3 échecs du
  service en 15 minutes), systemd remet seul la version précédente et relance la caméra ; la page *Diagnostics*
  l'annonce. Après 3 minutes de fonctionnement, la version est confirmée.
- Une version confirmée qui échoue (caméra débranchée, par exemple) est relancée sans limite, jamais abandonnée.
- Retour arrière manuel : il met fin à l'essai (pas de retour automatique vers la version qu'on vient de quitter).
- Programme système `aurion-helper` en version 4 (commande `app-rollback`) : pour en profiter, la carte SD doit
  porter l'image 1.12.1 ou plus récente (les mises à jour du système depuis le téléphone arrivent avec l'image A/B).

## 1.12.0

Objectif : n'installer que les versions publiées par le projet, première brique d'une caméra mise à jour boîtier
fermé.

- **Versions signées** : chaque binaire publié est signé (Ed25519) par le workflow Release, dans un environnement
  GitHub qui attend l'approbation du propriétaire. La caméra refuse tout binaire non signé ou signé par une autre
  clé, qu'il vienne de GitHub ou d'un envoi depuis le téléphone. Protège d'une release fabriquée par un tiers (compte
  ou jeton GitHub compromis) et d'un binaire envoyé par quelqu'un connecté au Wi-Fi Aurion.
- **Clé de secours** : une seconde clé publique, dont la partie privée reste hors ligne, permet de remplacer la clé
  principale sans ouvrir le boîtier (procédure dans DEX.md § 5).
- **Envoi par fichier** : choisir les deux fichiers de la release, `aurion-arm64` et `aurion-arm64.sig`.
- Passage à la 1.12.0 : une caméra en 1.11.x l'installe normalement ; elle n'accepte ensuite que des versions
  signées.

## 1.11.3

Objectif : fermer les risques de sécurité qui ne demandent pas le matériel.

- **Mise à jour depuis GitHub vérifiée** : le binaire téléchargé est comparé à l'empreinte SHA-256 publiée avec lui
  (`aurion-arm64.sha256`). Empreinte absente ou différente : rien n'est installé. Avant, un téléchargement tronqué ou
  modifié en chemin pouvait être installé.
- **Mot de passe du Wi-Fi de maintenance** (partage de connexion du téléphone) écrit dans un fichier NetworkManager
  réservé à root, comme celui du hotspot depuis la 1.11.0 : il ne passe plus en ligne de commande. Un partage de
  connexion en WPA3 seul reste possible (ancienne méthode en repli).
- **Service durci** : options systemd compatibles avec le helper root (`ProtectHome`, `ProtectKernelLogs`,
  `RestrictNamespaces`…), exposition mesurée par `systemd-analyze security` de 8,8 à 7,5.
- **Image de base figée** : Raspberry Pi OS Lite du 15/09/2026, vérifiée par son empreinte SHA-256 à chaque
  fabrication (avant : « la dernière », sans contrôle). Les mises à jour de sécurité Debian restent appliquées.
- Fin d'une mise à jour depuis GitHub : le résultat est enregistré avant de lever le drapeau « en cours ». Dans
  l'intervalle, la page Diagnostics pouvait lire « interrompue » et cesser de suivre une mise à jour réussie (la
  première fabrication de la 1.11.3 s'est arrêtée sur ce test).
- **10 paquets inutiles retirés de l'image** : outils Python d'installation, strace, htop, v4l-utils,
  wireless-tools, traductions de NetworkManager, man-db, ntfs-3g (les clés NTFS passent par le pilote du noyau).

## 1.11.2

Objectif : un Pi plus réactif et plus sobre, sans rien changer à ce que fait la nuit (les 23 nuits simulées donnent
exactement les mêmes journaux et fichiers qu'en 1.11.1).

### Réactivité
- La boucle de nuit tourne dans sa propre tâche. Avant, elle partageait la même tâche que le serveur web et le chien
  de garde systemd : pendant l'écriture d'un DNG de 20 Mo sur une clé lente, l'interface ne répondait plus et le chien
  de garde se taisait (systemd tue le service au bout de 180 s).
- Écritures et suppressions lourdes sur la clé (images de la nuit, darks, suppression depuis la galerie) faites hors
  des deux fils du serveur web.
- Aperçu : l'auto-exposition analyse la vignette EXIF (320×240) au lieu de décoder l'image 12 MP complète, jusqu'à
  4 fois par aperçu.
- Accueil : l'estimation d'autonomie ne relit plus la dernière nuit sur la clé toutes les 10 s (mise en cache 2 min,
  vidée à chaque suppression).

### Mémoire
- Réglages par défaut : le JPEG de chaque image (environ 5 Mo) et ses pixels ne sont plus copiés avant d'être
  enregistrés.
- Mise à jour envoyée depuis le téléphone : le fichier n'est plus copié une seconde fois (pic d'environ 256 Mo sur un Pi
  qui peut n'avoir que 1 Go), et la limite est la même partout (64 Mo).
- Cache des vignettes (disque en RAM partagé avec les captures) plafonné à 2000 fichiers.

### Photo
- Aperçu et darks utilisent exactement le même gain que la nuit (ils l'arrondissaient à 2 décimales, la nuit à 1) :
  les darks correspondent aux images.
- Darks refusés sans clé USB (ils remplissaient la carte SD).

### Premier démarrage
- LED, Bluetooth, audio et chien de garde matériel sont écrits dans `config.txt` dès la fabrication de l'image : ils
  ne prenaient effet qu'au deuxième démarrage, la première nuit tournait LED allumées près de l'objectif.
- Le premier démarrage n'attend plus `systemd-udev-settle` (obsolète et lent).

## 1.11.1

Objectif : corriger les défauts trouvés à la relecture complète du dépôt (30/09/2026), chacun avec son test.

### Photo
- **Exposition sans scintillement** : la régulation reprenait à chaque image le pas de l'image précédente, et
  l'exposition oscillait sans fin autour de la cible (environ ±20 % en capture, visible dans les timelapses). Le
  premier pas partait aussi toujours à +15 %, même sur un ciel déjà bien exposé. Chaque image corrige maintenant une
  fraction de l'écart, sans dépasser.
- **Sans clé USB, rien n'est écrit sur la carte SD** : le dossier de capture n'était pas vérifié comme point de
  montage, et une clé absente ou arrachée faisait remplir la carte SD (système compris). La nuit continue et
  signale l'erreur à chaque image.

### Lancement de la nuit
- « Lancer la nuit » et le départ automatique d'expédition attendent la fin d'une série de darks, d'un aperçu ou
  d'une mise à jour depuis GitHub. Avant : deux prises de vue en même temps (captures en échec, pause de 5 min), ou
  redémarrage du programme en pleine nuit.
- Une plage horaire dont le début égale la fin est refusée à l'enregistrement : la nuit n'aurait jamais démarré,
  avec le Wi-Fi déjà coupé. Une configuration déjà enregistrée reste chargée au démarrage.

### Mise à jour depuis le téléphone
- Une mise à jour pouvait échouer au hasard (« le nouveau binaire ne démarre pas : Text file busy ») quand le
  serveur lançait un autre programme au même instant, ce qu'il fait en permanence (helper, vcgencmd). L'essai du
  nouveau binaire réessaie maintenant pendant 1 s. Reproduit en test (1 échec sur 65 à 150 passages chargés,
  0 sur 400 après correction).

### Clé USB (helper root)
- Pi démarrant sur un SSD USB : sa partition de démarrage n'est plus montée comme clé photo, et « Préparer la clé »
  ne le compte plus comme une seconde clé.
- « Préparer la clé » refusait la vraie clé quand un disque SATA ou PCIe était listé après elle.

### Installation
- **Installation en une ligne (`get.sh`) réparée** : elle ne trouvait plus l'archive (réponse de l'API GitHub lue
  ligne à ligne) et s'arrêtait sans message. L'empreinte SHA-256 est désormais obligatoire, et le jeton GitHub ne
  passe plus en ligne de commande.
- **Compilation sur le Pi réparée** (`./install.sh` sans archive, `scripts/setup.sh`) : le script appelait un
  fichier inexistant.

### Publication
- Jeton GitHub en écriture limité à l'étape qui déplace le tag `edge` (il restait disponible pendant la compilation
  et les tests).
- Une erreur passagère de l'API GitHub ne refait plus une release existante (seul « introuvable » déclenche une
  publication).
- Une release lance aussi les tests du helper root et ShellCheck (quelques secondes).
- Caches de compilation séparés pour la CI et la release (la CI récupérait le cache arm64 de la release et
  recompilait tout) ; les PR Dependabot ne lancent plus la compilation arm64 ni le test d'image.

## 1.11.0

Non publiée séparément : son contenu est sorti avec la 1.11.1 (tag refusé par GitHub, voir DAT.md § 10).

Objectif : rappel des darks en fin de nuit, derniers points de sécurité fermés, et consommer le moins de minutes GitHub Actions possible
sans perdre l'envoi à ARBOR.

### Rappel « faites vos darks » (PLAN_ACTION Q2)

- En fin de nuit, Aurion calcule les réglages moyens des photos enregistrées : ISO, temps de pose (arrondi à la
  milliseconde), écart minimum et maximum, et température moyenne du processeur quand elle est disponible. Ils sont
  écrits dans `config/dark_reminder.json` et dans le `session.log` de la nuit. Une nuit reprise après une coupure
  complète les moyennes au lieu de les remplacer ; une nuit sans photo enregistrée ne demande pas de darks.
- Au prochain allumage, l'accueil affiche l'encadré **Faites vos darks** avec ces réglages et un bouton qui lance
  10 darks exactement à ces valeurs. L'encadré disparaît quand la série réussit, ou avec *Ignorer*. Une série faite
  depuis la page Cadrage à d'autres réglages le laisse en place.
- API : `GET /api/darks/reminder`, `POST /api/darks/reminder/dismiss`.
- Tests : calcul des moyennes et fusion après reprise, persistance, disparition du rappel (série complète avec un
  faux `rpicam-still`), nuit simulée de bout en bout, et un cas dans le test navigateur.

### Sécurité
- Mot de passe du Wi-Fi Aurion écrit dans un fichier de connexion NetworkManager réservé à root (0600), et non plus
  passé en argument de `nmcli`, où tout processus du Pi pouvait le lire un court instant. Format vérifié avec le
  lecteur de NetworkManager 1.46 (nom du réseau et mot de passe relus à l'identique, espaces et caractères spéciaux
  compris). Si NetworkManager refuse le fichier, l'ancienne méthode prend le relais : le Wi-Fi démarre toujours.
- Registre des risques de l'image : network-manager (CVE-2026-10805, CVE-2025-9615) et sudo (CVE-2026-82474)
  acceptés après lecture des vecteurs CVSS, tous en attaque locale (détail dans AUDIT_SECURITE.md).
- rsync gardé : `raspi-firmware`, indispensable au démarrage du Pi, en dépend. La version corrigée reste imposée à
  la fabrication.

### Code
- Boucle de la nuit découpée en étapes (`orchestrator::run` passe de 620 lignes à une suite d'appels), décisions
  testées une à une : fenêtre de la nuit, extinction avant la nuit (Pi 5), arrêt sur clé pleine, confirmation
  d'aurore, pause après 5 échecs caméra, RAW gardé pendant une aurore, rythme de capture, journal des images
  (15 tests de plus). Aucun changement de comportement : les 23 nuits simulées produisent exactement les mêmes
  journaux, fichiers, extinctions et réveils qu'avant. Prépare l'intervalle adaptatif et les rafales (Q4, Q5).

### Chaîne de publication
- Un seul job par push sur `main` (workflow Release) : binaire edge, et pour une nouvelle version, image, release et
  envoi à ARBOR. Le workflow Edge est fusionné dedans ; une release compile une seule fois (son binaire sert d'edge).
- Envoi du SBOM de l'image à ARBOR dans le job de la release, juste après la publication. Avant, un second
  workflow déclenché par la fin de la release retéléchargeait et remontait l'image de 400 Mo, et affichait
  « Aurion_Image : skipped » sur chaque push, ce qui laissait croire que l'envoi n'avait pas lieu.
- Envoi à ARBOR à chaque release seulement : plus de passage à chaque push ni chaque lundi. Renvoi manuel possible
  (workflow ARBOR, un job), qui reprend le SBOM de l'image publié avec la dernière release (quelques Mo) au lieu de
  retélécharger l'image entière.
- CI sur les pull requests seulement (la même modification était testée deux fois, au push puis à la PR), en un
  seul job, annulée par un nouveau push. Chrome et Node du runner réutilisés (plus de téléchargement du navigateur).
  Compilation arm64 et test de l'image seulement si l'empaquetage change.
- Documentation seule (`docs/`, `*.md`) : aucun workflow lancé. Plus d'artefacts stockés (les SBOM sont dans les
  releases). Dependabot passe en mensuel.

## 1.10.5

Objectif : fermer les 33 vulnérabilités ouvertes sur l'image carte SD (plan ARBOR du 29/09/2026). Aucun changement
de l'application.

- rsync 3.4.1+ds1-5+deb13u4 remplacé par 3.5.0+ds1-0+deb13u1 (correctif Debian trixie-security) : 33 CVE fermées,
  dont 5 critiques (CVE-2026-53790, CVE-2026-70460, CVE-2026-53791, CVE-2026-70452, CVE-2026-53793) et 19 élevées.
  rsync est un outil local, non joignable depuis le Wi-Fi Aurion.
- La fabrication de l'image échoue si rsync reste sous cette version (archive de sécurité Debian non atteinte) :
  une image publiée porte forcément le correctif.

## 1.10.4

Aucun changement de l'application ni de l'image. Version de contrôle de la chaîne de publication :
- actions GitHub figées par empreinte de commit, passées en versions récentes (checkout 7, upload-artifact 7,
  setup-node 7, action-gh-release 3) ; Dependabot avec 7 jours d'attente ;
- registre des risques acceptés de l'image (AUDIT_SECURITE.md).

## 1.10.3

- En-têtes du noyau et compilateur réellement retirés de l'image : Debian les protège du nettoyage automatique, ils
  sont maintenant nommés un par un, et la fabrication échoue s'ils restent. Image 1.10.2 : 387 Mo (748 Mo en 1.10.1).


Objectif : une image plus légère à télécharger et encore moins exposée, sans rien changer à l'application.

- 47 paquets de plus retirés (environ 455 Mo installés) : en-têtes du noyau et leur compilateur, micrologiciels de
  puces Wi-Fi absentes du Raspberry Pi (Atheros, MediaTek, Realtek, Libertas ; le Wi-Fi du Pi, Broadcom, reste),
  PPP, rpi-update, pastebinit, wget, rich et pygments (seul correctif proposé par ARBOR sur l'image).
- Documentation, pages de manuel et traductions du système retirées (environ 190 Mo) ; les licences restent.
- Zones libérées effacées avant compression.
- La fabrication s'arrête si un paquet indispensable disparaît (démarrage, noyaux Pi 4 et Pi 5, Wi-Fi, EEPROM,
  réseau) ou si un outil appelé par Aurion manque.


Objectif : une image plus sûre, suivie en continu par ARBOR.

### Image carte SD allégée et à jour
- Mises à jour de sécurité Debian appliquées à la fabrication de l'image.
- 92 paquets inutiles pour une caméra hors ligne retirés : accès à distance (rpi-connect), cloud-init, compilateurs,
  débogueur, Bluetooth (déjà désactivé), partage SMB, archiveurs, bibliothèques Python et Go associées. La
  fabrication s'arrête si un outil utilisé par Aurion disparaît.
- `hwclock` ajouté (paquet util-linux-extra) : l'heure donnée par le téléphone est de nouveau écrite dans le module
  horloge. Il manquait dans l'image 1.10.0, où cette écriture était ignorée sans erreur.
- Bibliothèque de test `rand` 0.8.6 (RUSTSEC-2026-0097). Elle n'est pas dans le binaire du Pi.

### Suivi des vulnérabilités (CI)
- Nouveau workflow **ARBOR**, deux projets : l'application (SBOM Syft, Semgrep, Trivy) à chaque push sur `main`,
  et le système de l'image carte SD (633 paquets Debian) après chaque release ; les deux chaque lundi.
- Envoi direct par l'API d'ARBOR (`scripts/arbor-upload.sh`), SBOM de l'image par `scripts/image-sbom.sh`.
- Chaque release publie `aurion-sbom.cdx.json` et `aurion-image-sbom.cdx.json`.

## 1.10.0

Objectif : une mise en route du soir la plus courte possible, dans le froid, et une clé neuve qui marche du premier
coup.

### Allumage rapide (hors première installation)
- Le Wi-Fi Aurion démarre **en premier** : la clé USB est montée ensuite, en parallèle (avant, une clé absente ou non
  reconnue retardait le Wi-Fi d'environ 20 s). Sur une carte SD neuve seulement, la clé passe d'abord pour reprendre
  les réglages.
- Services inutiles coupés à l'installation : attente du réseau au démarrage, fichier d'échange sur la carte SD,
  mises à jour `apt` automatiques ; pas d'écran de démarrage.
- Détection de la caméra lancée en arrière-plan au démarrage : la première page s'affiche tout de suite.
- Temps réel mesuré : *Diagnostics*, « Wi-Fi prêt après l'allumage » (et journal).

### Préparer la clé
- Bouton **Préparer la clé** : sur l'accueil quand une clé est branchée mais illisible (non formatée, ext4…), et
  dans *Stockage* (mode expert). Efface la clé et la formate en exFAT (nom AURION) après confirmation avec son
  modèle et sa taille, puis la monte et y copie les réglages.
- `aurion-helper usb-format` : clés USB uniquement (jamais la carte SD, un disque NVMe ou SATA, ni le disque du
  système), une seule clé branchée ; version du helper 3.

## 1.9.0

Objectif : tout-en-un. Un fichier à graver (système + application), la caméra prête en quelques minutes, et une
carte SD qu'on peut regraver sans rien perdre.

- Image au nom fixe **aurion-raspios-arm64.img.xz** : lien permanent vers la dernière version
  (`releases/latest/download/aurion-raspios-arm64.img.xz`), page de release centrée sur ce fichier.
- **Réglages gardés sur la clé USB** (`aurion-reglages.json`, écrit à chaque enregistrement) et repris
  automatiquement au premier démarrage d'une carte SD neuve ; la clé est la mémoire de la caméra.
- Au démarrage, la clé est montée avant le Wi-Fi Aurion : le mot de passe repris s'applique tout de suite ; le
  fichier de réinitialisation du mot de passe marche aussi au premier démarrage.
- Guide : système ou application, quoi mettre à jour et comment ; durées de mise en route.

## 1.8.0

Objectif : RAW seul, photos à la suite, le moins de consommation possible, et des cycles essai / correction de
quelques minutes depuis le téléphone.

### Photo et stockage
- **RAW seul par défaut** (DNG), photos **à la suite** : la pause entre deux photos vaut 0 par défaut, la pose
  choisie par l'exposition automatique donne la cadence. Réglable (*Pause entre deux photos*).
- Miniatures de galerie aussi pour les nuits en RAW seul.
- Autonomie de la clé calculée sur le **débit réel** de la dernière nuit ; taille type d'un DNG de nuit ramenée à
  14 Mo (mesure de terrain 12 à 15 Mo). Correction des chiffres de stockage de la 1.7 (surestimés).
- Durée réelle de chaque prise enregistrée (`capture_ms` dans `event.jsonl`).

### Consommation
- Surveillance (*Aurores seulement*) : plus aucun RAW lu ni écrit tant que l'aurore n'est pas confirmée.
- Profil d'énergie de nuit (`aurion-helper power-profile`) : processeur au minimum en surveillance, normal en
  capture, port Ethernet coupé s'il n'y a pas de câble.
- Option expérimentale **Prise directe** (`rpicam-still --immediate`) à comparer sur le terrain.

### Mises à jour sans ordinateur
- **Mettre à jour depuis GitHub** (*Diagnostics*) : canal stable (dernière release) ou développement (pré-release
  `edge` reconstruite à chaque modification de `main`). Le Pi rejoint le partage de connexion du téléphone, télécharge,
  vérifie, installe, puis revient sur son Wi-Fi ; résultat conservé après le redémarrage.
- **Revenir à la version précédente** en un geste.
- Version affichée avec le commit pour les versions de développement (`1.8.0-edge.xxxxxxx`).
- Le binaire nu `aurion-arm64` est joint à chaque release ; `curl` ajouté aux paquets installés.
- Version du programme système (`aurion-helper version`) vérifiée : *Diagnostics* signale quand l'image ou le
  `.deb` doit être réinstallé.

### Tests
- 220 tests Rust (30 nuits simulées, dont RAW à la suite avec vraie durée de pose, surveillance sans RAW,
  profils d'énergie ; mise à jour contre un faux GitHub, retour arrière), 57 cas du helper, 29 étapes navigateur.

## 1.7.0

Objectif : poser Aurion pour une expédition de plusieurs semaines, dans l'ordre stable, fiable, simple, complet.

### Autonomie sur plusieurs nuits
- **Mode expédition** : à l'allumage, la nuit démarre seule 5 min après la dernière utilisation de l'interface,
  seulement si l'heure est juste (téléphone ou horloge matérielle) et la clé présente.
- **Raspberry Pi 5** : réveil programmé par son horloge (RTC) 10 min avant la nuit suivante ; si une nuit est lancée
  plus de 2 h avant son début, il s'éteint et se rallume seul au lieu d'attendre allumé.
- Horloge matérielle lue au démarrage (Pi 5 ou module DS3231) ; l'heure envoyée par le téléphone met aussi
  l'horloge matérielle à jour.
- Reprise après coupure : même dossier de nuit, numérotation continue, fichiers incomplets nettoyés ; une nuit
  lancée le matin pour le soir reprend correctement.

### Photos et stockage
- **Un dossier par nuit** sur la clé : `sessions/<nuit>/RAW`, `JPG`, `thumbs`, journaux, et **`aurores.csv`**
  (images avec aurore, de la plus forte à la plus faible, noms des JPG et RAW).
- Nouveau format **JPG + RAW des aurores** : JPEG toute la nuit pour le timelapse, RAW pendant les aurores et
  10 min après ; plusieurs nuits tiennent sur une clé.
- ZIP d'une nuit organisé comme le dossier de la clé ; galerie compatible avec les photos des versions précédentes
  (à la racine de la clé).
- Autonomie de la clé affichée en nuits ; les fichiers vides ou tronqués ne faussent plus l'estimation.

### Fiabilité
- La galerie ne liste plus qu'au plus 1000 images récentes par requête (et filtre par nuit) : plus de page figée
  avec des dizaines de milliers de photos.
- L'heure est renvoyée par le téléphone à chaque chargement de page (et de nouveau si le Pi en doute).

### Tests
- 212 tests Rust (27 nuits simulées, dont démarrage automatique, veille et réveil du Pi 5, RAW pendant les aurores,
  reprise dans le même dossier), 48 cas du helper root, 29 étapes navigateur.

## 1.6.0

Objectif : poser Aurion le soir, récupérer ses photos le matin, sans friction.

### Interface
- Nouvel accueil unique : vérifications « Prêt pour la nuit ? » (caméra, clé et autonomie en heures, heure,
  alimentation, température, mot de passe), choix du mode (Toute la nuit / Aurores seulement), de la durée et du
  format, bouton **Lancer la nuit**, écran « Nuit en cours », résumé de la dernière nuit.
- Téléchargement des **RAW seuls** en un geste (accueil) et boutons RAW / JPG / Tout pour chaque nuit (Photos).
- Menu unique, **mode simple** (5 entrées) et **mode expert** (réglages fins, presets, stockage).
- Premier démarrage : choix du mot de passe Wi-Fi depuis l'accueil, appliqué aussitôt.
- L'ancien tableau de bord redirige vers l'accueil. Rafraîchissement suspendu quand l'écran est éteint.

### Autonomie et fiabilité
- **Reprise automatique d'une nuit interrompue** (batterie vide ou changée) : Wi-Fi 5 min avec compte à rebours,
  annulable, puis reprise jusqu'à la fin prévue ; 3 reprises au plus.
- Mot de passe Wi-Fi oublié : fichier `aurion-reset-wifi.txt` sur la clé USB.
- Changement du Wi-Fi appliqué immédiatement (plus besoin de redémarrer).

### API
- `GET /api/preflight`, `GET /api/night/last`, `POST /api/night/resume/cancel`.
- `GET /api/gallery/sessions/:name/download?only=raw|jpg` (filtre inconnu refusé).

### Documentation
- Nouveaux : DAT, DEX, spécifications fonctionnelles, conception UX, ce journal.
- Guide de démarrage, audits, tests et plan d'action mis à jour.

### Tests
- 194 tests Rust (dont 20 nuits simulées en temps virtuel, 4 sur la reprise après coupure), 28 étapes navigateur.

## 1.5.0

- Image carte SD prête à flasher construite et publiée automatiquement, installation au premier démarrage.
- Sécurité : helper root unique, anti-CSRF, anti-DNS-rebinding, mise à jour contrôlée, mot de passe jamais exposé.
- Photo : analyse sur miniature EXIF, balance des blancs fixe, verrou d'exposition, pixels chauds, empilement,
  darks, classement des meilleures aurores.
- Batterie : Bluetooth, audio et LED coupés, journaux en RAM, écritures atomiques, réparation de la clé au montage.
- Tests unitaires, API, sécurité, simulation, non-régression, installeur, helper, image, navigateur.
