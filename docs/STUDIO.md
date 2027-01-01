# Aurion Studio : nettoyer vos RAW et les envoyer à labo-photo

## Installer

Un seul fichier, rien à installer :
[Windows](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-windows.exe) ou
[Linux](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-linux).

- **Windows** : double-clic. Si « Windows a protégé votre ordinateur » s'affiche : *Informations complémentaires*, puis
  *Exécuter quand même* (le programme n'a pas de signature payante).
- **Linux**, dans le dossier du téléchargement :

  ```bash
  chmod +x aurion-studio-linux && ./aurion-studio-linux
  ```

## Utiliser

1. **Vos photos** : la clé USB de la caméra, un dossier copié, ou un projet déjà sur le NAS.
2. **Où les envoyer** : nouveau projet, projet existant, ou sur cet ordinateur pour l'instant.
3. **Lancer**. Vous pouvez arrêter et relancer : ce qui est fait n'est pas refait.

Le NAS est trouvé tout seul s'il a une lettre de lecteur (Windows) ou s'il est monté (Linux).

**De retour de voyage**, si l'iPad a déjà envoyé les photos : choisissez le projet du NAS. Les photos propres prennent la
place des originales ; étoiles, sélection et réglages de labo-photo restent.

## Ce qui arrive sur le NAS

| Dossier du projet | Contenu |
|---|---|
| `01_Aurion/RAW` | photos propres, à trier et retoucher |
| `01_Aurion/Originaux Aurion` | RAW de la caméra, intacts, non montrés par labo-photo |
| `01_Aurion/JPG` | tous les JPEG de la nuit, pour le timelapse |

Chaque copie est relue et comparée avant de remplacer quoi que ce soit. Aurion Studio n'efface rien sur la clé USB.

## À savoir

- **Temps** : 10 à 30 secondes par photo.
- **Force** (*Réglages*) : 85 conseillé. Trop lisse ? 60.
- **Depuis la clé**, les photos de dark de la caméra sont utilisées ; depuis le NAS, non. Avec la ZWO, préférez la clé.
- Une étoile à peine plus brillante que le bruit peut disparaître.
- Seules les photos marquées « aurore » sont nettoyées. Anciennes nuits sans marque : cochez *Toutes les photos*.

Comment ça marche et ligne de commande : [GUIDE_PHOTO.md](GUIDE_PHOTO.md).
