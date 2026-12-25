# Consommation sur batterie et protection contre les coupures

## 1. Économies d'énergie

| Mesure | Où | Effet |
|---|---|---|
| Analyse sur la miniature EXIF 320×240 au lieu de l'image 12 Mpx | `core/jpeg.rs`, `adapters/rpi/camera_rpi.rs` | environ 230 fois moins de calcul par image (§ bench) ; CPU presque au repos entre deux poses, **capteur moins chaud donc moins de bruit thermique dans les RAW** |
| Aucun décodage ni ré-encodage des photos par défaut | `DenoiseConfig` (tout désactivé) | le JPEG et le DNG de `rpicam-still` sont écrits tels quels |
| Miniature de galerie = miniature EXIF | `orchestrator::save_thumbnail` | plus d'encodage par image |
| Wi-Fi coupé pendant la nuit (radio éteinte) | `aurion-helper ap-stop` | le poste le plus gourmand après le CPU |
| Bluetooth, audio désactivés ; LED éteintes | `install.sh` (bloc `config.txt`) | quelques dizaines de mA ; **aucune lumière parasite près de l'objectif** |
| Services inutiles arrêtés (bluetooth, ModemManager, triggerhappy) | `install.sh` | moins de réveils |
| Runtime limité à 2 threads | `main.rs` | moins de réveils CPU |
| Journaux en RAM | `install.sh` | pas d'écriture sur la carte SD |
| Surveillance (*Aurores seulement*) : une photo JPEG par minute (12 Mpx par défaut, seule sa vignette est analysée), aucun RAW tant que l'aurore n'est pas confirmée ; processeur au minimum | `orchestrator`, `aurion-helper power-profile watch` | moins de calcul et d'écriture par photo de surveillance |
| *Aurores seulement* : retour en surveillance 45 min après la dernière aurore (réglable, 0 = jamais) | `orchestrator::watch_again` (1.21.0) | plus de capture à la suite jusqu'au matin pour une aurore de 10 minutes |
| Photos de surveillance réduites (2028×1520, même cadrage), option des *Réglages experts*, désactivée par défaut | `capture_watch`, `capture.small_watch` (1.21.0) | gain **non mesuré** : voir [PROTOCOLE_ENERGIE.md](PROTOCOLE_ENERGIE.md) |
| Caméra oubliée allumée : extinction après 1 h sans utilisation hors nuit (réglable, 0 = jamais). En expédition, seulement si le Pi 5 a pu programmer son réveil | `orchestrator::idle_power_off` (1.21.0) | la batterie ne se vide plus au fond du sac |
| Port Ethernet coupé la nuit sans câble | `aurion-helper power-profile` | un circuit de moins alimenté |
| Rien le jour : extinction à la fin de chaque nuit ; Pi 5 éteint jusqu'au soir (réveil par son horloge) au lieu d'attendre allumé | `orchestrator`, `aurion-helper rtc-wake` | toute la batterie sert aux nuits (détail : GUIDE_EXPEDITION.md) |
| Interface : rafraîchissement suspendu quand l'écran du téléphone est éteint ou l'onglet caché | `js/common.js` (`aurionPoll`) | moins de requêtes, moins de réveils du Pi pendant la préparation |

Pour aller plus loin (non appliqué automatiquement, faute de mesure sur le matériel) : débrancher l'écran HDMI, limiter la fréquence CPU
(`arm_freq`), utiliser un Pi 4 plutôt qu'un Pi 5 (consommation au repos plus faible). Ordres de grandeur et mesure :
voir [PROTOCOLE_ENERGIE.md](PROTOCOLE_ENERGIE.md) (tâche E1, mesure réelle avec un testeur USB).

## 2. Coupures de courant : ce qui est garanti

| Donnée | Protection | Après une coupure |
|---|---|---|
| Photos (JPEG, DNG, miniatures) | écriture sous un nom temporaire, `fsync`, renommage, `fsync` du dossier | chaque photo est complète ou absente, jamais tronquée |
| Journal de session (`event.jsonl`, `session.log`) | `fsync` toutes les 6 images (environ 1 min) et en fin de nuit | au plus la dernière minute de journal perdue |
| Système de fichiers de la clé (FAT32/exFAT) | vérification et réparation automatiques à chaque montage (`systemd-mount --fsck=yes`) ; option `flush` en FAT32 | une clé « sale » est réparée au démarrage suivant |
| Configuration | écriture atomique (fsync + renommage), droits 0600 | ancienne ou nouvelle version, jamais un fichier vide |
| Binaire (mise à jour) | copie `.new` vérifiée puis renommage atomique ; `.prev` conservé | l'ancienne version reste utilisable |
| Carte SD | journaux en RAM, `noatime`, pas de mises à jour automatiques | très peu d'écritures, donc très peu de risque |
| Batterie qui s'épuise | arrêt propre sur sous-tension persistante (3 contrôles de suite) | `sync` puis extinction |
| Blocage du système | watchdog matériel (redémarrage) et watchdog systemd (relance du service) | reprise automatique |
| Nuit figée alors que le programme répond encore (1.21.0) | le battement envoyé à systemd s'arrête si la nuit n'avance plus : chaque étape a une échéance (15 min de plus que sa durée prévue) | relance du service, puis reprise de la nuit |
| Clé USB débranchée ou qui refuse les écritures (1.21.0) | nouvel essai de montage toutes les 30 s, journaux rouverts, numérotation continuée ; rien n'est écrit sur la carte SD à la place | la nuit continue ; après 30 min sans clé, arrêt propre pour garder la batterie |
| Bilan de la nuit (1.21.0) | `night_report.json`, écrit toutes les 30 min et à la fin | l'accueil dit au réveil si tout s'est bien passé, et sinon pourquoi |
| Nuit interrompue (batterie vide, changée, câble arraché) | `night.json` écrit au lancement, supprimé en fin normale | au redémarrage : Wi-Fi 5 min (annulable depuis le téléphone), puis la nuit reprend seule jusqu'à la fin prévue, **dans le même dossier avec la numérotation qui continue** |
| Coupures qui se répètent | le compte des reprises repart de zéro après 30 minutes de photos | autant de reprises que nécessaire ; 3 coupures de suite sans 30 minutes de photos arrêtent la nuit (batterie à bout) |
| Pi 4 sans horloge, coupé en pleine nuit | l'heure est notée sur la carte SD toutes les 5 minutes | l'horloge repart au moins de cette heure : retard égal à la durée de la coupure, 5 minutes de plus au maximum, corrigé dès qu'un téléphone ouvre la page |
| Caméra muette pendant 30 minutes | liaison USB déjà réinitialisée toutes les 3 photos ratées, puis redémarrage du Raspberry Pi, **une fois par nuit** | la nuit reprend seule dans le même dossier ; si la caméra reste muette, elle est réessayée jusqu'au matin |
| Réglages abîmés ou disparus | copie du dernier démarrage réussi (`aurion.json.bak`) | remise en place, mot de passe Wi-Fi compris ; sinon ceux de la clé USB, sinon ceux d'usine |
| Fichiers incomplets d'une coupure (`.nom.part`) | jamais listés, supprimés au démarrage de la nuit suivante | la clé ne se remplit pas de fichiers inutilisables |
| Plusieurs semaines de photos | un dossier par nuit (création de fichiers rapide même avec des dizaines de milliers d'images), galerie limitée aux images récentes par requête | pas de ralentissement ni de page figée au fil de l'expédition |

## 3. Recommandations terrain

- Clé USB de bonne qualité en **exFAT**, 128 Go ou plus en RAW. Un DNG non compressé de 12,3 Mpx sur 16 bits pèse environ 24 Mo (taille réelle à vérifier au premier essai) : au plus environ 78 Go pour une nuit de 9 h à une image toutes les 10 s (moins en pratique, le temps de pose s'ajoute à l'intervalle).
- Batterie capable de fournir 3 A en continu ; câble court et épais (les chutes de tension viennent souvent du câble).
- Froid : les batteries perdent 30 à 50 % de capacité vers -10 °C ; garder la batterie au chaud (poche, boîtier isolé).
