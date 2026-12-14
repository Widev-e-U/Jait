// Run inside the standard browser image. A stable container name prevents two
// gateway processes from mounting the same Chromium data directory concurrently.
export function profileBrowserArgs(key: string, setup?: 'store' | 'settings') {
  if (!/^[a-f0-9]{64}$/.test(key)) throw new Error('Invalid browser profile');
  return ['--mount', `type=volume,source=jait-browser-${key},target=/profile`,
    '-e', `JAIT_BROWSER_MODE=${setup ?? 'automation'}`];
}

export const profileBrowserScript = `set -eu
export DISPLAY=:99
# Keep the tab strip and window buttons outside the private viewer's input
# area. Clip in server coordinates so scaling and fullscreen cannot expose them.
height=720
viewer_args=()
if [[ "$JAIT_BROWSER_MODE" != automation ]]; then
  tab_height=41
  viewer_args=(-clip "1280x$height+0+$tab_height")
  height=$((height + tab_height))
fi
Xvfb :99 -screen 0 "1280x\${height}x24" &
for i in $(seq 1 50); do
  if [[ -S /tmp/.X11-unix/X99 ]]; then break; fi
  sleep 0.1
done
openbox &
args=()
case "$JAIT_BROWSER_MODE" in
  settings) url=chrome://extensions/ ;;
  store) url=https://chromewebstore.google.com/category/extensions ;;
  automation)
    url=about:blank
    args=(--remote-debugging-port=9222)
    if [[ -n "\${JAIT_STAGEHAND_EXTENSION_ORIGIN:-}" ]]; then
      args+=(--enable-unsafe-extension-debugging "--remote-allow-origins=$JAIT_STAGEHAND_EXTENSION_ORIGIN")
    fi
    socat TCP-LISTEN:9223,bind=0.0.0.0,reuseaddr,fork TCP:127.0.0.1:9222 &
    ;;
esac
# The volume is exclusively mounted. Chromium's singleton links refer to the previous container.
rm -f /profile/SingletonLock /profile/SingletonCookie /profile/SingletonSocket
chromium --no-sandbox --user-data-dir=/profile --no-first-run --no-default-browser-check \\
  --disable-background-mode --disable-session-crashed-bubble --start-maximized --window-size=1280,$height "\${args[@]}" "$url" &
browser=$!
trap 'kill -TERM "$browser" 2>/dev/null || true; wait "$browser" || true; exit 0' TERM INT
x11vnc -display :99 "\${viewer_args[@]}" -nopw -localhost -xkb -forever -shared -noxdamage -rfbport 5900 &
if [[ "$JAIT_BROWSER_MODE" != automation ]]; then
  umask 077
  printf '%s: 127.0.0.1:5900\n' "$JAIT_VIEWER_TOKEN" > /run/jait-viewer
  websockify --web /usr/share/novnc/ --token-plugin TokenFile --token-source /run/jait-viewer 6080 2>/dev/null &
else
  websockify --web /usr/share/novnc/ 6080 127.0.0.1:5900 &
fi
wait "$browser"
`;
