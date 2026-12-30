; ccAppProxy NSIS uninstall hooks.
; Runs before the uninstaller removes installed files.

!macro NSIS_HOOK_PREUNINSTALL
  ; Stop the app first so a running instance cannot restore a 3P config
  ; after cleanup.
  nsExec::ExecToLog '"$SYSDIR\taskkill.exe" /F /IM "${MAINBINARYNAME}.exe"'
  Pop $0
  Sleep 300

  ; Remove app data, Windows Credential Manager entries ("CcAppProxy:*"),
  ; autostart values, and the Claude Desktop 3P gateway profile
  ; (configLibrary + gateway/deploymentMode keys) so Claude Desktop returns
  ; to normal sign-in.
  IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 ccappproxy_cleanup_done
    nsExec::ExecToLog '"$INSTDIR\${MAINBINARYNAME}.exe" --uninstall-cleanup'
    Pop $0
  ccappproxy_cleanup_done:
!macroend
