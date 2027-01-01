# Changer de caméra : plans B et C

> Préparé et testé en simulation. **Aucun IMX283 n'a encore été branché.** À valider sur table avant de partir.

| Plan | Caméra | Raspberry Pi | Quand |
|---|---|---|---|
| A | ZWO ASI294MC, en USB | Pi 4 ou Pi 5 | choix principal, voir [CAMERA_ZWO.md](CAMERA_ZWO.md) |
| B | IMX283 (20 Mpx, capteur 1 pouce), en nappe | **Pi 5 seulement** : il lui faut 4 voies de données, le Pi 4 n'en a que 2 | pas de ZWO correcte |
| C | IMX477 (HQ Camera), en nappe | Pi 4 ou Pi 5 | la ZWO tombe en panne en voyage |

Aurion est le même programme dans les trois cas. Il reconnaît la caméra branchée et adapte la taille des RAW, la règle
des étoiles filées et la mise au point.

## Plan C : passer de la ZWO à l'IMX477 (sur place)

1. Éteindre Aurion depuis la page, attendre 20 secondes, débrancher la batterie.
2. Débrancher la ZWO du port USB. Tant qu'elle est branchée, c'est elle qui prend les photos.
3. Brancher la nappe de l'IMX477 des deux côtés, **courant coupé**, loquets refermés.
4. Rebrancher. L'accueil ne doit montrer aucun point rouge sur la caméra.
5. *Réglages photo*, carte **Objectif** : focale et ouverture de l'objectif M12.
6. Refaire la mise au point, puis lancer la vérification d'Aurion.

Avant de partir, enregistrer un preset par caméra (*Mode expert*, *Presets*), par exemple « ZWO » et « IMX477 » :
l'étape 5 devient un seul geste.

Pour revenir à la ZWO : éteindre, la rebrancher, rallumer, reprendre le preset « ZWO ».

## Plan B : IMX283 sur Raspberry Pi 5 (à la maison)

1. Graver une **carte SD neuve** avec l'image Aurion : celle du Pi 4 reste intacte.
2. Nappe 22 broches côté Pi 5, courant coupé.
3. Déclarer la caméra : le Raspberry Pi ne la reconnaît pas tout seul. Au choix :
   - en SSH : `sudo aurion-helper camera imx283`, ou `sudo aurion-helper camera imx283 cam0` si la nappe est sur le
     connecteur CAM/DISP 0 ;
   - carte SD sur un ordinateur : dans `config.txt` (partition `bootfs`), mettre `camera_auto_detect=0`, puis ajouter à
     la fin une ligne `[all]` et une ligne `dtoverlay=imx283` (`dtoverlay=imx283,cam0` pour l'autre connecteur).
4. Redémarrer. L'accueil affiche *Caméra IMX283 détectée*. En SSH, `rpicam-hello --list-cameras` doit la citer.
5. Carte **Objectif** : focale et ouverture, mise au point, vérification d'Aurion.

Revenir à une caméra du Raspberry Pi : `sudo aurion-helper camera auto`, puis redémarrer.

| Point | IMX283 | IMX477 |
|---|---|---|
| Photo | 5472 x 3648, pixels de 2,4 µm | 4056 x 3040, pixels de 1,55 µm |
| RAW | 12 bits, environ 40 Mo (calcul) | 12 bits, 12 à 15 Mo la nuit (relevé sur le terrain), 24 Mo d'après le code de l'outil caméra |
| Clé de 128 Go, une photo toutes les 12 s | environ 10 heures : **vider la clé chaque matin** | au moins 17 heures |
| Gain maximal du capteur | 22,5 | 22,3 |

Les deux tailles de l'IMX477 se contredisent : à trancher au premier RAW, l'accueil retient 14 Mo jusque-là. Sur un Pi 5, le RAW par défaut subit une compression avec perte : Aurion
demande le mode non compressé pour garder les valeurs du capteur telles quelles.
