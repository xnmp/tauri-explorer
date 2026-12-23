; Included in setup.exe by tauri.windows.conf.json.

; Gives Windows its Open dialog back before the app goes (#2357). An update
; keeps it: the new version takes over the registration when it starts.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --unregister-file-dialog'
  ${EndIf}
!macroend
