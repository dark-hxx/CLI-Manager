; Embed the helper in both installer and uninstaller: never execute a script
; from the installation directory, where an older release could replace it.
!define CLI_MANAGER_CLEANUP_SCRIPT "${__FILEDIR__}\cleanup.ps1"

; Tauri's built-in check kills by process NAME after the hooks, including
; another installation during silent updates. Our hooks already verify the
; exact installed paths, so suppress that second, unscoped termination.
!ifmacrodef CheckIfAppIsRunning
  !macroundef CheckIfAppIsRunning
  !macro CheckIfAppIsRunning executableName productName
  !macroend
!endif

!macro CLI_MANAGER_STOP_INSTALLED_PROCESSES phase
  InitPluginsDir
  File /oname=$PLUGINSDIR\cli-manager-cleanup.ps1 "${CLI_MANAGER_CLEANUP_SCRIPT}"
  StrCpy $1 "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
  IfFileExists "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" 0 +2
    StrCpy $1 "$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe"
  nsExec::ExecToLog /TIMEOUT=30000 '"$1" -NoLogo -NoProfile -NonInteractive -ExecutionPolicy Bypass -File "$PLUGINSDIR\cli-manager-cleanup.ps1" -InstallDirectory "$INSTDIR" -Phase "${phase}" -LogPath "$TEMP\CLI-Manager-${phase}-cleanup.log"'
  Pop $0
  ${If} $0 != 0
    MessageBox MB_OK|MB_ICONSTOP "CLI-Manager cleanup failed or timed out. See Details and log: / 清理失败或超时，请查看详情和日志：$\r$\n$TEMP\CLI-Manager-${phase}-cleanup.log" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

!macro CLI_MANAGER_REGISTER_EXPLORER_MENU
  WriteRegStr HKCU "Software\Classes\Directory\shell\CLIManager" "" "Open CLI-Manager here"
  WriteRegStr HKCU "Software\Classes\Directory\shell\CLIManager" "MUIVerb" "Open CLI-Manager here"
  WriteRegStr HKCU "Software\Classes\Directory\shell\CLIManager" "Icon" "$INSTDIR\CLI-Manager.exe"
  WriteRegStr HKCU "Software\Classes\Directory\shell\CLIManager\command" "" '"$INSTDIR\CLI-Manager.exe" --open-terminal "%1"'
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CLIManager" "" "Open CLI-Manager here"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CLIManager" "MUIVerb" "Open CLI-Manager here"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CLIManager" "Icon" "$INSTDIR\CLI-Manager.exe"
  WriteRegStr HKCU "Software\Classes\Directory\Background\shell\CLIManager\command" "" '"$INSTDIR\CLI-Manager.exe" --open-terminal "%V"'
!macroend

!macro CLI_MANAGER_UNREGISTER_EXPLORER_MENU
  DeleteRegKey HKCU "Software\Classes\Directory\shell\CLIManager"
  DeleteRegKey HKCU "Software\Classes\Directory\Background\shell\CLIManager"
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro CLI_MANAGER_STOP_INSTALLED_PROCESSES install
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro CLI_MANAGER_STOP_INSTALLED_PROCESSES uninstall
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro CLI_MANAGER_REGISTER_EXPLORER_MENU
!macroend

!macro NSIS_HOOK_POSTUNINSTALL
  !insertmacro CLI_MANAGER_UNREGISTER_EXPLORER_MENU
!macroend
