# Fastube

Cliente de YouTube para Windows 11, ligero y sin navegador.

## Instalación

1. Instala los tres programas que necesita. Abre **Terminal** y ejecuta:

   ```powershell
   winget install --id mpv-player.mpv -e
   winget install --id yt-dlp.yt-dlp -e --skip-dependencies
   winget install --id OpenJS.NodeJS.LTS -e
   ```

2. Descarga [**fastube.exe**](https://github.com/javoJPG/Fastube/releases/latest/download/fastube.exe) y guárdalo en la carpeta que quieras.

3. Ábrelo con doble clic. Si Windows muestra un aviso, pulsa **Más información** y después **Ejecutar de todas formas**: sale porque el archivo no está firmado.

Si Fastube no encuentra algún programa, puedes indicar dónde está en **Ajustes**.

## Actualizar

Cierra Fastube y sustituye `fastube.exe` por el de la [última versión](https://github.com/javoJPG/Fastube/releases/latest). Tu historial, tus favoritos y tus ajustes se conservan.
