# Aurion

**Un Raspberry Pi et sa caméra deviennent un appareil photo autonome pour les aurores boréales.**

Posez-le dehors, lancez la nuit depuis votre téléphone, partez dormir. Le matin, vous récupérez les RAW, avec les
aurores déjà repérées. Pas d'ordinateur sur place, pas d'internet, pas d'application à installer.

## 1. Acheter

| Votre usage | Caméra | Prix complet |
|---|---|---|
| **Photo et timelapse**, avec un peu de paysage, dans un sac à dos | HQ Camera M12 + objectif 2,7 mm sans déformation (comme un 15 mm) | environ 345 € |
| **Science**, tout le ciel | ZWO ASI676MC avec son fisheye (pas encore essayée en vrai) | environ 710 € |

Liens et matériel accepté : **[liste d'achat](docs/HBOM.md)**.

## 2. Installer (15 minutes, une seule fois)

1. Avec [Raspberry Pi Imager](https://www.raspberrypi.com/software/), écrivez
   **[l'image Aurion](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-raspios-arm64.img.xz)** sur la
   carte micro-SD (*Utiliser une image personnalisée*, puis **Non** aux réglages).
2. Pi débranché : carte micro-SD, caméra, clé USB, puis l'alimentation en dernier. Les voyants restent éteints, c'est voulu.
3. Attendez 5 minutes. Sur le téléphone, rejoignez le Wi-Fi **Aurion**, mot de passe **aurora2024**.
4. La page s'ouvre seule (sinon <http://aurion.local>). Choisissez votre mot de passe, puis attendez **Prêt**.

## 3. Lancer une nuit

1. Caméra stable, vers le nord. **Cadrer (aperçu)**, puis mise au point guidée sur les étoiles.
2. Vérifiez **Prêt pour la nuit ?** : un point rouge dit quoi faire.
3. **Lancer la nuit**. Le Wi-Fi se coupe, vous pouvez partir. Aurion s'éteint seul à la fin.

Courant coupé ? Rebranchez : la nuit reprend seule.

## 4. Récupérer les photos

Rallumez et ouvrez la page : **Voir les plus belles** ou **Télécharger les RAW**. Ou **Éteindre Aurion**, puis branchez
la clé USB sur un ordinateur.

## 5. Réduire le bruit, sur votre PC

**[Aurion Studio](docs/STUDIO.md)** nettoie tous les RAW d'une nuit sans toucher aux originaux :
[Windows](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-windows.exe) ou
[Linux](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-linux).

## Un problème ?

| Symptôme | Solution |
|---|---|
| Pas de Wi-Fi Aurion | attendre 5 minutes, puis débrancher et rebrancher |
| Caméra non détectée | Pi débranché, remettre la nappe des deux côtés |
| Le Pi s'éteint seul | batterie 5 V / 3 A, câble court et épais |
| Mot de passe Wi-Fi oublié | fichier vide `aurion-reset-wifi.txt` sur la clé USB, puis rallumer : il redevient **aurora2024** |

Autres cas : [guide détaillé](docs/GUIDE_DEMARRAGE.md#en-cas-de-problème).

## Aller plus loin

- [Guide détaillé](docs/GUIDE_DEMARRAGE.md) : chaque étape, mises à jour, dépannage
- [Guide photo](docs/GUIDE_PHOTO.md) : objectif, timelapse, RAW, darks
- [Plusieurs nuits seul](docs/GUIDE_EXPEDITION.md)
- [Nouveautés](CHANGELOG.md) et [toute la documentation](docs/README.md)

<details>
<summary>Installer sur un Raspberry Pi OS déjà en place</summary>

Raspberry Pi OS Lite 64 bits (Bookworm ou Trixie), connecté à internet :

```bash
curl -fsSL https://raw.githubusercontent.com/PercyaDJ/Aurion/main/scripts/get.sh | sudo bash
```

Le mot de passe Wi-Fi est tiré au hasard et affiché à la fin. Détails : [DEPLOY_RPI.md](DEPLOY_RPI.md).
</details>

<details>
<summary>Développer</summary>

Rust, avec une caméra simulée pour tout tester sur PC :

```bash
cargo run -- serve --port 8080
cargo test
cargo clippy --all-targets -- -D warnings
```

Publier : changer `version` dans `Cargo.toml` et fusionner sur `main`. Voir [DAT.md](docs/DAT.md) (architecture),
[TESTS.md](docs/TESTS.md) et [GUIDE_DEVELOPPEMENT.md](docs/GUIDE_DEVELOPPEMENT.md).
</details>

Licence MIT. La bibliothèque des caméras ZWO (`native/asi/`) est aussi sous licence MIT, © ZWO Company.
