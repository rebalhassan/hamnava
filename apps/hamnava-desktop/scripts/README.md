# Layout regression

Run `npm run test:layout` from `apps/hamnava-desktop` with Chrome installed.
Set `CHROME_BIN` to the Chrome executable path if it is not available as
`google-chrome` (for example on Windows).

The check uses actual application CSS in isolated browser fixtures. It verifies
Settings scrolling and download-button reachability at exact 520×640, 420×480
and 1040×1280 CSS viewports, plus a 44-pixel ChatBar with attached snip and all
inline controls. It creates a temporary browser profile and removes it afterward;
it never invokes native IPC or downloads a model. React interaction/consent tests
run separately with `npm test`.

This does not certify Windows WebView2/high-DPI/native window behavior. Check
those manually after rebuilding the desktop application.
