# Guide détaillé

Le [README](../README.md) suffit pour une première nuit. Ce guide précise chaque étape.

Matériel : [liste d'achat](HBOM.md). Formatez la clé USB en **exFAT**.

## 1. Préparer la carte SD (10 minutes, une seule fois)

1. Sur l'ordinateur, installez **Raspberry Pi Imager** (gratuit, raspberrypi.com/software).
2. Téléchargez **[aurion-raspios-arm64.img.xz](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-raspios-arm64.img.xz)** (environ 600 Mo). Ce fichier contient tout :
   le système du Raspberry Pi et l'application Aurion. Le lien donne toujours la dernière version.
3. Dans Raspberry Pi Imager :
   - *Appareil* : votre modèle de Raspberry Pi ;
   - *Système d'exploitation* : tout en bas, **Utiliser une image personnalisée**, puis le fichier téléchargé ;
   - *Stockage* : la carte SD ;
   - à la question des réglages personnalisés, répondez **Non**.
4. Attendez la fin de l'écriture, retirez la carte.

## 2. Brancher le matériel (Raspberry Pi éteint et débranché)

1. **Caméra** : soulevez doucement le loquet du connecteur *CAMERA* du Pi, insérez la nappe à fond, contacts
   métalliques tournés vers les prises HDMI (Pi 4), rabaissez le loquet. Même chose côté caméra.
2. **Carte SD** : dans le lecteur sous le Pi.
3. **Clé USB** : dans un port USB (bleu de préférence).
4. **Alimentation** : en dernier, sur la prise USB-C.

Les voyants du Pi restent **éteints** : c'est volontaire, pour ne pas éclairer la photo et économiser la batterie.

## 3. Premier allumage (3 à 5 minutes)

Le Pi s'installe tout seul au premier démarrage, il peut redémarrer une fois. Ensuite, sur le téléphone :

1. Rejoignez le Wi-Fi **Aurion** : visez ce QR code avec l'appareil photo du téléphone (Android et iPhone le
   lisent sans application), puis acceptez de rejoindre le réseau. Sans QR code : réglages Wi-Fi, **Aurion**, mot de
   passe **aurora2024**.

   ![QR code du Wi-Fi Aurion d'usine (Aurion, aurora2024)](img/wifi-aurion-usine.svg)

2. La page Aurion s'ouvre toute seule. Sinon, ouvrez le navigateur à l'adresse **http://aurion.local** (ou
   **http://192.168.4.1:8080**). L'adresse `aurion.local` marche aussi quand la caméra est sur le partage de
   connexion du téléphone ou sur le Wi-Fi de la maison : iPhone, iPad, Android 12 et plus.
3. Un encadré **Protégez votre caméra** propose de choisir votre mot de passe Wi-Fi (10 caractères minimum).
   Le plus simple : **Créer un mot de passe unique**, **Enregistrer**, puis **Enregistrer l'étiquette** (une image avec
   le QR code et le mot de passe, à imprimer et à coller dans le boîtier).
   Le Wi-Fi Aurion redémarre aussitôt : reconnectez-vous avec le nouveau mot de passe. Pour un deuxième téléphone :
   **Afficher le QR code du Wi-Fi**.
4. Une seule fois : **Réglages**, carte **Lieu**, choisissez le site le plus proche, ou **Autre lieu** pour saisir la
   latitude et la longitude (une carte en ligne les donne, avant de partir). Le téléphone ne peut pas donner sa
   position sur le Wi-Fi Aurion. Avec le lieu, Aurion ne prend pas le ciel du crépuscule pour une aurore et peut faire la nuit **du crépuscule à l'aube** (case à cocher sous la
   plage horaire). L'accueil affiche alors les heures de ciel noir et la Lune du soir.

5. Seulement si votre objectif n'est pas le 2,7 mm de la configuration testée : **Réglages photo**, carte
   **Objectif**, choisissez sa focale et son ouverture (écrites sur l'objectif). La carte affiche la pose maximale
   avant que les étoiles filent (règle NPF).

L'heure du Pi se règle automatiquement sur celle du téléphone à chaque connexion.

## 4. Une nuit d'aurores

1. Installez la caméra face au nord, stable, objectif propre.
2. Accueil, **Cadrer (aperçu)** : **Capturer**, puis vérifiez le cadrage. L'aperçu affiché est réduit (plus rapide
   sur le Wi-Fi) ; **Loupe** montre l'image complète. Touchez **Toucher l'horizon**, puis la ligne d'horizon sur
   l'image : le ciel au-dessus est analysé, le sol en dessous ignoré (la zone ignorée est teintée en rouge).
3. Toujours sur *Cadrage*, une fois la nuit tombée : **Démarrer la mise au point**. La caméra photographie le centre
   du ciel toutes les quelques secondes et affiche la taille des étoiles en pixels. Tournez la bague de l'objectif
   très lentement : plus le chiffre est petit, plus c'est net ; la barre est pleine quand la photo est aussi nette
   que la meilleure vue jusqu'ici. Revenez au meilleur chiffre, puis **Arrêter la mise au point**.
4. Revenez à l'accueil. La liste **Prêt pour la nuit ?** vérifie la caméra, la clé USB (et le nombre d'heures
   de photos qu'elle peut contenir), l'heure et l'alimentation. Un point rouge empêche de lancer la nuit
   et dit quoi faire ; un point orange est un conseil.
5. Choisissez (les choix par défaut conviennent pour une première nuit) :
   - **Toute la nuit** (conseillé, idéal pour un timelapse) : photos à la suite, chaque pose durant le temps choisi
     par l'exposition automatique ; les photos avec aurore sont marquées ; ou **Aurores seulement** : surveille le
     ciel et ne commence à enregistrer qu'à la première aurore confirmée ;
   - la **durée** : la plage horaire habituelle (21:00 à 06:00) ou un nombre d'heures à partir de maintenant ;
   - les **photos** : RAW (conseillé), RAW + JPG ou JPG seul.
6. Appuyez sur **Lancer la nuit**. Le Wi-Fi se coupe au bout de 15 secondes, c'est normal : vous pouvez partir.
7. La caméra photographie seule et s'éteint seule à la fin.

**Coupure de courant pendant la nuit** (batterie vide ou changée, câble débranché) : rebranchez simplement.
Aurion rallume son Wi-Fi 5 minutes (au cas où vous voudriez annuler depuis le téléphone), puis reprend seul
la nuit jusqu'à l'heure de fin prévue.

## 5. Récupérer les photos

- **Bilan** : à la première visite, l'accueil dit combien de photos ont été prises et ce qui n'a pas marché (clé
  débranchée, caméra muette, batterie vide). **J'ai vu** le fait disparaître.
- **Sur le téléphone** : rallumez, reconnectez-vous au Wi-Fi Aurion. L'accueil affiche la **Dernière nuit**
  (nombre de photos, d'aurores, de RAW) avec trois boutons : **Voir les plus belles**, **Télécharger les RAW**,
  **Tout télécharger**. Dans *Photos*, onglet *Par session*, chaque nuit a ses boutons RAW, JPG et Tout.
- **Sur l'ordinateur ou l'iPad** : accueil, **Éteindre Aurion**, attendez 20 secondes, puis branchez la clé USB
  dessus : chaque nuit a son dossier dans `sessions/` (sous-dossiers `RAW` et `JPG`, et `aurores.csv`
  qui liste les images avec aurore, de la plus forte à la plus faible). Une fois les photos copiées, vous pouvez supprimer les dossiers de `sessions/`.
  Avant la nuit suivante, regardez sur l'accueil que la place est bien revenue.
- **En mode *Aurores seulement*** : 45 minutes après la dernière aurore, Aurion repasse en surveillance, puis
  reprend les photos à l'aurore suivante (*Réglages rapides*, *Économie de batterie*). Les 3 images de surveillance d'avant la confirmation sont aussi enregistrées
  (en JPEG), pour garder le début de l'aurore. Le dossier `watch/` contient une petite vignette par minute de
  surveillance, avec son score dans `event.jsonl`.

## Étiqueter les photos (aide à améliorer la détection)

Dans *Photos*, touchez une image : sous l'image agrandie, cinq boutons **Aurore**, **Pas d'aurore**, **Nuages**,
**Lune**, **Lumière parasite**. Un appui enregistre l'étiquette et passe à l'image suivante ; un second appui sur
la même étiquette la retire. Les étiquettes sont écrites dans `sessions/<nuit>/labels.csv` sur la clé (et dans le
ZIP de la nuit). Elles serviront à mesurer la justesse de la détection et, plus tard, à entraîner un classifieur.

## Mettre à jour

| Quoi | Comment |
|---|---|
| **L'application** (presque toujours) | *Diagnostics*, **Mettre à jour depuis GitHub** : saisissez le partage de connexion du téléphone, appuyez, puis activez ce partage. Résultat à la reconnexion, retour arrière en un geste |
| **Le système**, quand *Diagnostics* le demande | regravez la dernière image sur la carte SD |

Rien n'est perdu : photos et réglages (`aurion-reglages.json`) sont sur la clé USB et repris au démarrage.

## Plusieurs nuits d'affilée

Cochez **Départ automatique** sur l'accueil : chaque soir la nuit démarre seule. Tout est expliqué dans
[GUIDE_EXPEDITION.md](GUIDE_EXPEDITION.md).

## Menu simple et mode expert

Le menu ne montre que l'essentiel : Accueil, Photos, Cadrage, Réglages photo, Diagnostics.
Cochez **Mode expert** en bas du menu pour afficher les réglages fins, les presets et le stockage
(le choix est mémorisé sur le téléphone).

## En cas de problème

| Symptôme | Solution |
|---|---|
| Le Wi-Fi « Aurion » n'apparaît pas | attendre 5 minutes au premier démarrage ; débrancher et rebrancher l'alimentation |
| La page ne s'ouvre pas | taper http://aurion.local ou http://192.168.4.1:8080 dans le navigateur |
| Point rouge « Clé USB absente » | rebrancher la clé ; en essayer une autre |
| Point rouge « Clé USB à préparer » | la clé n'est pas lisible (neuve non formatée, format d'ordinateur Linux…) : bouton **Préparer la clé** sous le point rouge. **Tout son contenu est effacé** |
| Point rouge « Caméra non détectée » | Pi débranché, vérifier la nappe (sens et loquet) des deux côtés |
| Point orange « Caméra … au lieu de la HQ Camera » | une autre caméra que la HQ Camera (IMX477) est branchée : elle peut fonctionner, mais gain, taille des RAW, pose maximale et autonomie annoncés sont calculés pour la HQ Camera |
| « Caméra occupée » | un aperçu, des darks, la vérification ou la mise au point sont en cours : attendre la fin et réessayer |
| « La caméra ne répond plus » | nappe mal enfoncée ou abîmée le plus souvent : Pi débranché, remettre la nappe des deux côtés |
| « Mémoire de la caméra insuffisante » | redémarrer le Pi ; si cela revient, envoyer le rapport (*Diagnostics*) |
| Mise au point : « Aucune étoile mesurée » | ciel nuageux ou encore clair, bouchon sur l'objectif, ou image très floue : tourner la bague plus franchement |
| Point rouge « Alimentation trop faible » ou le Pi s'éteint seul | batterie 5 V / 3 A, câble court et épais |
| Mot de passe Wi-Fi oublié | sur un ordinateur, créez un fichier vide nommé `aurion-reset-wifi.txt` à la racine de la clé USB, rebranchez la clé sur le Pi et rallumez : le mot de passe redevient **aurora2024** (le fichier est renommé `.done`, vos photos ne sont pas touchées) |
| « Nuit interrompue » à l'allumage alors que vous voulez récupérer vos photos | appuyez sur **Annuler la reprise** |

Pour les réglages photo (RAW, timelapse, darks) : [GUIDE_PHOTO.md](GUIDE_PHOTO.md).
