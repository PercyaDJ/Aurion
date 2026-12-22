# Caméras USB ZWO

| Fichier | Rôle |
|---|---|
| `aurion-asi.c` | Programme séparé qui prend une photo avec la bibliothèque ZWO. Installé dans `/opt/aurion/asi/`. |
| `libASICamera2-arm64.so`, `ASICamera2.h` | Bibliothèque officielle ZWO 1.41 et son en-tête, licence MIT (`LICENCE-ZWO.txt`). |
| `faux-asi.c` | Fausse bibliothèque pour les tests (`tests/zwo_tests.rs`, banc virtuel). |

**Pourquoi un programme à part ?** La bibliothèque ZWO est fermée et demande la glibc, alors qu'Aurion est un
binaire statique (musl). Séparée, elle peut planter ou se bloquer sans arrêter la nuit.

**Chaîne d'une photo :** Aurion → `aurion zwo-still` (mêmes options que `rpicam-still`, développe le JPEG et écrit le
DNG) → `aurion-asi capture` → bibliothèque ZWO.

**Origine de la bibliothèque :** paquet Debian `libasi 1.410+20260315193124-1` (arm64), fichier `libASICamera2.so.1.41`
non modifié. `scripts/package.sh` vérifie son empreinte (`SHA256SUMS`) avant chaque fabrication.
