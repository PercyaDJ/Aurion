# Stratégie et résultats des tests

Résultat au 23/09/2026 : **tous les tests passent.**

| Type de test | Où | Nombre | Ce qui est vérifié |
|---|---|---|---|
| Unitaires | `src/**` (`#[cfg(test)]`) | 123 | validation des entrées, config, exposition, détection, débruitage, JPEG/EXIF, machine d'état, sécurité HTTP, stockage, parseurs, reprise de nuit, estimation de l'autonomie de la clé, réinitialisation du mot de passe par la clé, rangement par nuit et `aurores.csv`, horloge matérielle (RTC), moyennes du rappel des darks et fusion après reprise |
| Intégration | `tests/integration_tests.rs` | 7 | cycle de vie complet avec les simulateurs |
| Contrat d'API | `tests/api_tests.rs` | 25 | chaque route utilisée par les pages répond avec les champs attendus ; règles métier (darks, presets, heure) ; vérifications avant la nuit (prêt, clé absente, mode expédition) |
| Sécurité | `tests/security_tests.rs` | 19 | traversée de chemin, injection Wi-Fi, CSRF, DNS rebinding, fuite du mot de passe, taille des requêtes, mise à jour OTA |
| Galerie | `tests/gallery_tests.rs` | 13 | dossiers par nuit et photos des anciennes versions, liste, miniatures, sessions, ZIP (contenu vérifié, RAW seuls, JPEG seuls, filtre inconnu refusé), dernière nuit, suppression |
| Simulation | `tests/simulation_tests.rs` | 50 | nuits entières en temps virtuel : clé perdue puis retrouvée, nuit figée, retour en surveillance, extinction automatique, SAFE, FILTER, plage horaire, caméra en panne ou absente, disque plein, RAW, rechargement à chaud, hotspot, captures façon Pi (JPEG 1280×960 + EXIF), pixels chauds, empilement, verrou d'exposition, classement des aurores, **reprise après coupure** (reprise seule pour le temps restant, annulation depuis le téléphone, nuit déjà finie ignorée, marqueur présent seulement pendant la nuit, même dossier et numérotation continue), **expédition** (démarrage automatique après 5 min sans activité, jamais sans heure fiable, réveil programmé du Pi 5, veille jusqu'à la nuit puis reprise), dossier par nuit et `aurores.csv`, RAW seulement pendant les aurores, **RAW seul à la suite** (cadence donnée par la vraie durée de pose), **surveillance sans aucun RAW**, profils d'énergie selon la phase, **rappel des darks** écrit en fin de nuit aux réglages moyens (et aucun sans photo enregistrée) |
| Rappel des darks | `tests/dark_reminder_tests.rs` | 3 | rappel servi puis ignoré, disparition quand une série à ces réglages réussit (faux `rpicam-still`), maintien après une série à d'autres réglages |
| Non-régression | `tests/regression_tests.rs` | 11 | un test par bug corrigé + valeurs de référence de la détection (écart toléré 5 %) |
| Mise à jour en ligne | `tests/update_tests.rs` | 3 | téléchargement depuis un faux GitHub (curl), fichier non conforme refusé, requêtes invalides, retour arrière |
| Caméra USB ZWO | `tests/zwo_tests.rs` | 7 | toute la chaîne avec le vrai programme de capture et une fausse bibliothèque ZWO : photo et RAW relus, petites photos et mise au point, capteur carré, poses enchaînées, pannes et leurs conseils, photo abandonnée qui libère la caméra (demande `cc`) |
| Helper root | `tests/helper_test.sh` | 130 cas | arguments valides et malveillants, commandes générées, crochets ignorés sous sudo |
| Banc virtuel | `tests/banc/banc.sh` | 8 scénarios | Aurion installé comme sur un Pi (vrai systemd, vrai sudo, vrai helper root ; caméra, Wi-Fi et clé simulés) : nuit avec clé perdue ou en lecture seule, coupure de courant, programme figé, mise à jour depuis la version précédente, retour arrière, clé pleine, Wi-Fi qui rate son démarrage, deux nuits d'expédition sur un faux Pi 5, caméra USB ZWO débranchée en pleine nuit. Sur demande : endurance |
| Image carte SD | `tests/image_test.sh` | 11 contrôles | fabrication de l'image sur une copie factice de Raspberry Pi OS : partition agrandie, système de fichiers sain, Aurion et l'installation au premier démarrage présents, compte de maintenance, SSH désactivé |
| Installeur | `tests/install_test.sh` | 39 contrôles | installation dans une fausse racine, mise à jour, mode paquet, réparation d'une config invalide, désinstallation |
| Interface (bout en bout) | `tests/e2e/ui_test.mjs` | 48 étapes | les 8 pages dans Chromium, format téléphone : aucune erreur JavaScript, accueil (vérifications, rappel des darks, dernière nuit, lien RAW), menu simple puis expert, redirection de l'ancien tableau de bord, mot de passe au premier démarrage, réglages enregistrés sur disque, presets, galerie, téléchargements RAW / JPG par nuit, meilleures aurores, darks, mode expédition et format RAW des aurores, lancement de la nuit depuis l'accueil |
| Fumée ARM | manuel (qemu) | - | le binaire arm64 final démarre, sert les pages et l'API, bloque le CSRF |
| Analyse statique | clippy, shellcheck | - | 0 avertissement en mode `-D warnings` |
| Dépendances | cargo audit | 233 crates | aucune vulnérabilité ; voir AUDIT_SECURITE.md |
| Couverture | cargo llvm-cov | - | 82,4 % des lignes (mesure de la 1.5.0) |

Total Rust : **431 tests**, dont 50 simulations de nuit qui s'exécutent en environ 2 min (4 cœurs, sans optimisation) grâce au temps virtuel
(`tokio::time::pause` : chaque attente de l'orchestrateur avance l'horloge instantanément).

## Lancer les tests

```bash
cargo test                                          # 413 tests Rust
cargo clippy --all-targets -- -D warnings           # analyse statique (ajouter --features rpi)
bash tests/helper_test.sh                           # helper root
sudo -E bash tests/install_test.sh target/debug/aurion   # installeur (fausse racine, root requis)
bash scripts/package.sh && sudo bash tests/image_test.sh  # image carte SD (root, périphériques loop)
bash tests/banc/banc.sh                             # banc virtuel (docker et root, 15 min)
cd tests/e2e && npm install && node ui_test.mjs     # navigateur (après cargo build)
cargo llvm-cov --summary-only                       # couverture (cargo install cargo-llvm-cov)
cargo audit                                         # dépendances (cargo install cargo-audit)
```

La CI GitHub Actions (`.github/workflows/ci.yml`) exécute tout cela à chaque pull request, en un seul job (hors
documentation seule). Le banc virtuel tourne à côté, quand la partie système a pu changer. L'archive, le paquet Raspberry Pi et le test de fabrication de l'image ne tournent que si la
PR touche l'empaquetage (`Cargo.toml`, `Cargo.lock`, `scripts/`, `deploy/`, `config/`). Une release relance
`cargo test`, les tests du helper et ShellCheck avant de publier.

Les SBOM de l'application et de l'image carte SD partent vers ARBOR avec Semgrep et Trivy à chaque release
(`release.yml`), ou à la demande (`arbor.yml`) (voir
AUDIT_SECURITE.md, section 5).

## Principes

- **Aucun test ne touche la machine** : dossiers temporaires, simulateurs de caméra / stockage / réseau / système,
  helper en simulation, installeur dans une fausse racine.
- **Temps virtuel** pour l'orchestrateur : horloge injectée (`TokioClock`), nuits de 8 h testées en quelques secondes.
- **Injection de pannes** : caméra qui échoue N fois, caméra absente, clé qui se remplit, config invalide.
- **Valeurs de référence** : les scores de détection sur ciel synthétique sont figés ; tout changement d'algorithme se voit.
- **Un test par bug** : chaque défaut corrigé a son test de non-régression.

## Ce que les tests ne couvrent pas (matériel requis)

| Point | Comment le valider |
|---|---|
| `rpicam-still` réel (options `--thumb`, `--denoise`, `--awb`, `--raw`) | preview puis courte nuit, vérifier les DNG et la miniature de galerie |
| Caméra ZWO réelle (USB, couleurs, durée, consommation) | essais 13 à 16 de ESSAIS_JANVIER_2027.md |
| Hotspot NetworkManager et portail captif | se connecter au Wi-Fi « Aurion » depuis iOS et Android |
| Montage USB udev + réparation `--fsck` | brancher une clé, débrancher l'alimentation pendant une capture, rebrancher |
| Économie d'énergie (`config.txt`) | mesurer le courant avec un testeur USB avant / après |
| Temps de traitement sur Pi | `/opt/aurion/aurion bench` |

Protocole conseillé pour le premier essai : voir PLAN_ACTION.md, tâche V1.
