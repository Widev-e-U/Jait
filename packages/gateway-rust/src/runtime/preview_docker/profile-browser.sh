# Entrypoint inside the standard browser image, exclusively for private setup.
set -eu
export DISPLAY=:99
case "$JAIT_BROWSER_MODE" in
  settings) url=chrome://extensions/ ;;
  store) url=https://chromewebstore.google.com/category/extensions ;;
  teams|teams-calendar)
    url="${JAIT_SIGN_IN_URL:?missing private sign-in destination}"
    unset JAIT_SIGN_IN_URL
    ;;
  *) exit 1 ;;
esac
# Chromium can ignore chrome:// URLs passed on its command line. Keep the
# startup page in the disposable container, outside the user's profile.
mkdir -p /etc/chromium/policies/managed
printf '{"RestoreOnStartup":4,"RestoreOnStartupURLs":["%s"]}\n' "$url" > /etc/chromium/policies/managed/jait-private.json
umask 077
printf '%s: 127.0.0.1:5900\n' "$JAIT_VIEWER_TOKEN" > /run/jait-viewer
unset JAIT_VIEWER_TOKEN

# Clip the tab strip and window controls on the server, before scaling.
tab_height=41
height=$((720 + tab_height))
Xvfb :99 -screen 0 "1280x${height}x24" &
for i in $(seq 1 50); do
  if [[ -S /tmp/.X11-unix/X99 ]]; then break; fi
  sleep 0.1
done
openbox &
# The stable container name is the cross-process lock on this volume.
rm -f /profile/SingletonLock /profile/SingletonCookie /profile/SingletonSocket
chromium --no-sandbox --user-data-dir=/profile --no-first-run --no-default-browser-check \
  --disable-background-mode --disable-session-crashed-bubble --start-maximized --window-size=1280,$height &
browser=$!
trap 'kill -TERM "$browser" 2>/dev/null || true; wait "$browser" || true; exit 0' TERM INT
x11vnc -display :99 -clip "1280x720+0+$tab_height" -nopw -localhost -xkb -forever -shared -noxdamage -rfbport 5900 &
websockify --web /usr/share/novnc/ --token-plugin TokenFile --token-source /run/jait-viewer 6080 2>/dev/null &
wait "$browser"
