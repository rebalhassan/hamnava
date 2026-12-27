; The build puts these next to hamnava.exe. The MSI bundler collects them by
; itself; the NSIS one does not, and the app cannot start without them. A
; missing file stops the build.
!macro NSIS_HOOK_POSTINSTALL
  SetOutPath "$INSTDIR"
  File "${MAINBINARYSRCPATH}\..\transcribe.dll"
  File "${MAINBINARYSRCPATH}\..\ggml.dll"
  File "${MAINBINARYSRCPATH}\..\ggml-base.dll"
  File "${MAINBINARYSRCPATH}\..\ggml-cpu.dll"
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  Delete "$INSTDIR\transcribe.dll"
  Delete "$INSTDIR\ggml.dll"
  Delete "$INSTDIR\ggml-base.dll"
  Delete "$INSTDIR\ggml-cpu.dll"
!macroend
