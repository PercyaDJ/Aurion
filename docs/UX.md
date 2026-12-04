# Conception de l'expérience (UX / UI)

Version couverte : **1.19.0**.

## 1. Principe directeur

Aurion doit se comporter comme un appareil, pas comme un ordinateur. Analogie : un réveil. On règle l'heure,
on appuie sur un bouton, on n'y pense plus. Tout ce qui ressemble à de l'informatique (adresses, fichiers,
phases techniques) est caché ou traduit en phrases courantes.

Deux niveaux d'usage coexistent :
- **Simple** : l'accueil suffit pour poser la caméra, lancer la nuit et récupérer les photos.
- **Expert** : un interrupteur dans le menu révèle tous les réglages fins, sans rien retirer au débutant.

## 2. Frictions identifiées et réponses

| Friction (avant 1.6) | Réponse |
|---|---|
| Deux écrans d'entrée (accueil puis tableau de bord) avant de pouvoir lancer | un seul accueil qui contient tout le parcours ; l'ancien tableau de bord redirige |
| Bouton « Déconnexion, lancer la capture » : libellé technique | **Lancer la nuit**, avec le résumé de ce qui va se passer dans la confirmation |
| Alertes techniques (« Clé USB non montée ») sans solution | liste « Prêt pour la nuit ? » : un point vert, orange ou rouge et, sous chaque point, **quoi faire** |
| Aucune idée de la place restante en heures | « environ 4 h 48 de photos avec ces réglages », recalculé selon le format choisi |
| Mode SAFE / FILTER : jargon | « Toute la nuit » (idéal timelapse) et « Aurores seulement » (économise la clé) |
| Changement du mot de passe caché dans les réglages avancés, actif au redémarrage | encadré au premier démarrage, appliqué aussitôt, procédure de secours affichée |
| Mot de passe oublié : regraver la carte | fichier `aurion-reset-wifi.txt` sur la clé USB |
| Récupérer les RAW : galerie, onglet, sélection | « Dernière nuit » sur l'accueil : **Télécharger les RAW** en un geste ; boutons RAW / JPG / Tout sur chaque nuit |
| Nuit perdue si la batterie lâche | reprise automatique, annulable depuis le téléphone |
| Menu de 9 entrées | 5 entrées en mode simple, 8 en mode expert |
| Expédition : relancer la nuit chaque soir depuis le téléphone | case **Plusieurs nuits (expédition)** : la nuit démarre seule quand on quitte la page ; carte explicative sur l'accueil (et raison si le départ est en attente) |
| Des milliers de photos mélangées à la racine de la clé | un dossier par nuit avec `RAW/`, `JPG/` et `aurores.csv` à ouvrir dans un tableur |
| Choisir entre tout en RAW (clé pleine) et JPG seul (pas de RAW) | format **JPG + RAW des aurores** ; autonomie de la clé en nuits |
| Pendant la nuit, l'écran affichait des phases (`CALIBRATION`, `RUN`) | écran « Nuit en cours » avec trois consignes claires |
| Mise au point à l'œil sur un aperçu 12 Mpx, sans aide (avant 1.19) | mode **Mise au point** sur la page Cadrage : photo du centre du ciel toutes les quelques secondes, un chiffre (taille des étoiles) et une barre « meilleur jusqu'ici » |
| Zone ciel réglée par un pourcentage dans les réglages experts | **Toucher l'horizon** sur l'aperçu ; le réglage expert reste là |
| Focale à saisir dans les réglages experts, règle des 500 | carte **Objectif** dans *Réglages photo* : focale et ouverture dans la liste du README, pose maximale par la règle NPF affichée |
| Mot de passe Wi-Fi tapé sur chaque téléphone | QR code dans ce guide pour le réseau d'usine ; après un changement de mot de passe, QR code du nouveau réseau, affiché seulement sur demande (il contient le mot de passe) |
| Aperçu de plusieurs Mo sur le Wi-Fi | copie réduite à 1280 px ; pleine résolution seulement dans la **loupe** |
| Messages bruts de `rpicam-still` | consignes (caméra absente, occupée, qui ne répond plus, mémoire), message d'origine entre parenthèses |
| Autonomie annoncée sur une hypothèse de durée de prise | la vérification prend une photo aux réglages de nuit et annonce la cadence mesurée |
| Choisir entre pose longue (ciel profond) et pose courte (rayons nets) avant la nuit | case **Priorité aurore** dans *Réglages photo*, cochée par défaut, avec une phrase d'explication ; l'accueil de nuit dit quand la pose est raccourcie (1.20.0) |
| Pixels chauds du capteur inconnus avant de traiter | case « Bouchon mis » dans la vérification : une pose de 2 s dans le noir compte les pixels chauds ; sans la case, l'étape est sautée sans erreur, et un rappel invite à retirer le bouchon (1.20.0) |

## 3. Écrans

| Écran | Contenu | Mode |
|---|---|---|
| Accueil | reprise éventuelle, mot de passe (premier démarrage), vérifications (dont le lieu et le ciel du soir : heures de ciel noir, Lune), choix de la nuit, **Lancer la nuit**, dernière nuit, cadrage, extinction | simple |
| Nuit en cours | remplace l'accueil dès que la nuit démarre : consignes, rien à toucher, porte de détection en cours (crépuscule, Lune), programme d'exposition en cours (priorité aurore, rampe crépusculaire) | simple |
| Photos | toutes les images, par nuit (RAW / JPG / Tout), meilleures aurores ; étiquetage en un geste dans l'image agrandie (Aurore, Pas d'aurore, Nuages, Lune, Lumière parasite ; l'image suivante s'affiche), étiquette visible sur la vignette ; `#best` et `#sessions` ouvrent directement l'onglet | simple |
| Cadrage | aperçu réduit, loupe en pleine résolution, zone exclue, **Toucher l'horizon**, **Mise au point**, darks | simple |
| Réglages photo | ISO, pose, objectif (focale, ouverture, pose maximale NPF), intervalle, format, lieu (liste de sites ou latitude/longitude ; `#lieu` ouvre la carte), plage horaire ou du crépuscule à l'aube (option : dès le crépuscule nautique), priorité aurore | simple |
| Réglages experts | balance des blancs, verrou d'exposition, débruitage, détection, réseau | expert |
| Presets | réglages enregistrés | expert |
| Stockage | espace, état de la clé | expert |
| Diagnostics et mise à jour | version, capteurs, journal, mise à jour, Wi-Fi maison | simple |

## 4. Règles d'interface

- **Une action principale par écran**, visuellement dominante (dégradé aurore). Les actions secondaires sont en contour.
- **Toujours dire quoi faire** : chaque erreur ou alerte est suivie d'une consigne concrète.
- **Pas de cul-de-sac** : un point rouge explique comment le lever ; « Plus tard » existe pour le mot de passe.
- **Confirmation seulement pour l'irréversible** : lancer la nuit (le Wi-Fi va se couper), éteindre, supprimer.
- **Libellés en français courant**, heures au format « 4 h 48 », pas d'unité technique sans explication.
- **Thème sombre** obligatoire : lisible la nuit, n'éblouit pas, ne pollue pas les photos voisines.
- **Téléphone d'abord** : conçu et testé à 390 px de large, gros boutons.
- **Accessibilité** : contrastes du thème sombre, `aria-label` sur le menu, animations coupées si le téléphone
  demande de réduire les mouvements.
- **Sobriété** : le rafraîchissement automatique s'arrête quand l'écran du téléphone s'éteint ou que l'onglet est
  caché (moins de réveils du Pi et du téléphone).

## 5. Implémentation

- Menu unique généré par `js/common.js` (`AURION_MENU`), interrupteur « Mode expert » mémorisé dans le
  navigateur (`localStorage`, clé `aurionExpert`).
- `aurionPoll(fn, ms)` remplace `setInterval` : rafraîchissement suspendu quand la page est cachée.
- L'accueil s'appuie sur `/api/preflight`, `/api/night/last`, `/api/config`, `/api/disconnect`,
  `/api/night/resume/cancel`.
- Le QR code du Wi-Fi est demandé au serveur avant l'enregistrement du nouveau mot de passe (le Wi-Fi redémarre
  3 s après) puis gardé dans la page : il reste affichable une fois le téléphone coupé du réseau.
- La mise au point est une boucle de la page sur `POST /api/focus/shot` ; le meilleur chiffre est tenu par la page
  (remis à zéro à chaque démarrage).
- Tests : `tests/e2e/ui_test.mjs` (accueil, menu simple et expert, redirection, mot de passe et QR code, lancement
  de la nuit, téléchargements par nuit, objectif, aperçu réduit et loupe, horizon touché, mise au point avec des
  réponses de l'API simulées).

## 6. Pistes suivantes

- Mesurer sur le terrain le temps entre l'allumage et le lancement de la nuit (objectif : moins de 2 minutes).
- Mesurer sur le matériel la demi-largeur de flux d'une bonne mise au point avec l'objectif 2,7 mm, pour afficher
  aussi un repère absolu (« net ») en plus du « meilleur jusqu'ici ».
- Installation complète dans l'image (I-2) et mot de passe propre à chaque caméra imprimé avec son QR code : ce sont
  les deux étapes qui restent pour descendre vers 12 actions.
