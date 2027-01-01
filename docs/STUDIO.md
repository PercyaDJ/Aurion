# Aurion Studio : réduire le bruit sur votre PC

Vous donnez le dossier d'une nuit, il rend des RAW propres à retoucher.

## Utiliser

1. Téléchargez la dernière version :
   [Windows](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-windows.exe) ou
   [Linux](https://github.com/PercyaDJ/Aurion/releases/latest/download/aurion-studio-linux). Rien à installer.
2. Copiez la nuit sur le PC (plus rapide que depuis la clé USB).
3. **Windows** : double-clic, puis choisissez le dossier. Si Windows affiche « a protégé votre ordinateur », cliquez sur
   *Informations complémentaires*, puis *Exécuter quand même* : le programme n'a pas de signature payante.

   **Linux**, dans le dossier du téléchargement :

   ```bash
   chmod +x aurion-studio-linux && ./aurion-studio-linux
   ```

4. Les résultats sont dans le sous-dossier `studio` : un DNG à retoucher et un JPEG éclairci pour trier, par photo.

Les originaux ne sont **jamais** modifiés. Arrêté en cours de route ? Relancez : il reprend où il en était.

## À prévoir

- **Place** : autant que la nuit, soit environ 27 Mo par photo de la HQ Camera.
- **Temps** : 4 à 7 secondes par photo sur un processeur à 4 cœurs, soit 1 à 2 heures pour 900 photos.
- **Mémoire** : environ 1 Go utilisé.

## Comment ça marche

Comme une équipe qui restaure un tableau : elle compare plusieurs photos du même tableau pour retrouver ce qui n'a pas
bougé, et retouche seulement le reste.

1. Les défauts du capteur sont corrigés : pixels chauds, bandes horizontales.
2. Chaque photo est comparée aux 5 précédentes et aux 5 suivantes. Ce qui est identique (paysage, ciel calme) est fusionné.
   Ce qui a bougé (aurore, étoiles) ne l'est pas : pas de fantôme.
3. Le bruit restant est réduit, plus fort là où peu de photos ont été fusionnées.

## Limites

- Une étoile à peine plus brillante que le bruit peut disparaître.
- Les étoiles les plus faibles reviennent en blanc : leur couleur est perdue dans le bruit.
- L'aurore rapide ne profite que de l'étape 3 : les photos sont trop espacées pour la suivre.

## Réglages (facultatifs)

```bash
./aurion-studio-linux --force 60 --voisines 3 /chemin/de/la/nuit
```

`--force` : de 0 (rien) à 100 (maximum), 85 par défaut. Trop lisse à votre goût ? Essayez 60. `--voisines` : photos
comparées de chaque côté, 5 par défaut. Pour refaire une nuit avec d'autres réglages, supprimez d'abord son dossier `studio`.
