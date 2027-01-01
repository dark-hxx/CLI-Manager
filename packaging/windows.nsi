Unicode true
RequestExecutionLevel user
ManifestDPIAware true
!ifdef DEV
  SetCompressor /SOLID zlib
!else
  SetCompressor /SOLID lzma
!endif
!include "MUI2.nsh"
!include "x64.nsh"
!include "FileFunc.nsh"
!include "WordFunc.nsh"
!include "nsDialogs.nsh"
!include "Win\COM.nsh"

!ifdef DEV
  !define APP "CLI-Manager Dev"
  !define DISPLAY_NAME "${APP} (GPUI)"
  !define INSTALL_ID "CLI-Manager-GPUI-Dev"
  !define LEGACY_INSTALL_ID "FarDock Dev"
!else
  !define APP "CLI-Manager"
  !define DISPLAY_NAME "${APP} (GPUI)"
  !define INSTALL_ID "CLI-Manager-GPUI"
  !define LEGACY_INSTALL_ID "FarDock"
!endif
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${INSTALL_ID}"
!define LEGACY_REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${LEGACY_INSTALL_ID}"
!define EXE_NAME "cli-manager.exe"
!define MARKER ".cli-manager-install-data"
!define LEGACY_MARKER ".fardock-install-data"
Var ExistingDir
Var LegacyDir
Var LegacyFound
!define LINK_DIR "$SMPROGRAMS\${APP} (GPUI)"
!define LINK "${LINK_DIR}\${APP}.lnk"
!define DESK "$DESKTOP\${APP} (GPUI).lnk"
!define VERB "Software\Classes\Directory"
Var Passive
Var Update
Var NoLinks
Var RunAfter
Var InstalledVersion
Var Comparison
Var Alternative
Var Reinstall
Var DeleteChoice
Var DeleteData
!define MUI_ICON "..\assets\app.ico"
!define MUI_UNICON "..\assets\app.ico"
Name "${APP} ${VERSION}"
InstallDir ""
OutFile "${OUTPUT}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} Setup"
VIAddVersionKey "LegalCopyright" "CLI-Manager contributors"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPassive
!insertmacro MUI_PAGE_WELCOME
Page custom Maintenance MaintenanceLeave
!define MUI_PAGE_CUSTOMFUNCTION_PRE DirectoryPage
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_NOAUTOCLOSE
!define MUI_FINISHPAGE_RUN
!define MUI_FINISHPAGE_RUN_FUNCTION RunApp
!define MUI_FINISHPAGE_RUN_TEXT "$(RunLabel)"
!define MUI_FINISHPAGE_SHOWREADME
!define MUI_FINISHPAGE_SHOWREADME_TEXT "$(DesktopLabel)"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION DesktopLink
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipPassive
!define MUI_PAGE_CUSTOMFUNCTION_SHOW FinishShow
!insertmacro MUI_PAGE_FINISH
UninstPage custom un.Confirm un.ConfirmLeave
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString Unsupported ${LANG_ENGLISH} "This package requires 64-bit Windows."
LangString Unsupported ${LANG_SIMPCHINESE} "此安装包需要 64 位 Windows。"
LangString Conflict ${LANG_ENGLISH} "Unsafe or unrelated installation folder, data folder or shortcut. Use an empty, local folder without links."
LangString Conflict ${LANG_SIMPCHINESE} "安装目录、数据目录或快捷方式不安全或不属于当前安装。请使用不含链接的本地空目录。"
LangString MultipleInstalls ${LANG_ENGLISH} "Separate ${DISPLAY_NAME} and legacy ${LEGACY_INSTALL_ID} installations were found at:$\r$\n$ExistingDir$\r$\n$LegacyDir$\r$\nFor safety, setup made no changes. Resolve the duplicate installations first."
LangString MultipleInstalls ${LANG_SIMPCHINESE} "检测到 ${DISPLAY_NAME} 与旧 ${LEGACY_INSTALL_ID} 安装登记指向不同目录：$\r$\n$ExistingDir$\r$\n$LegacyDir$\r$\n为避免覆盖或误删数据，安装器未作任何修改。请先确认要保留的安装。"
LangString OtherFile ${LANG_ENGLISH} "The selected folder contains an unrelated item: $2. Choose a separate ${APP} (GPUI) folder. Installers can stay in it."
LangString OtherFile ${LANG_SIMPCHINESE} "所选目录中还有其他文件或文件夹：$2。请选择 ${APP} (GPUI) 专用目录，安装包可以留在里面。"
LangString Busy ${LANG_ENGLISH} "Cannot replace ${APP}. Close the running application and try again."
LangString Busy ${LANG_SIMPCHINESE} "无法更新 ${APP} 文件，请退出应用后重试。"

LangString Kept ${LANG_ENGLISH} "Some data was retained. Check $INSTDIR\data for links or locked files."
LangString Kept ${LANG_SIMPCHINESE} "部分数据已保留，请检查 $INSTDIR\data 中的链接或占用文件。"

!include "wizard.nsh"
!include "integration.nsh"

; Reject volume roots, aliases, network drives and reparse points in any ancestor.
; Only the installer may encounter components that do not yet exist.
!macro DirectoryChecks PREFIX
Function ${PREFIX}CheckInstallationPath
  StrLen $0 "$INSTDIR"
  IntCmp $0 3 invalid invalid
  IntCmp $0 220 +1 +1 invalid
  StrCpy $0 "$INSTDIR" 2 1
  StrCmp $0 ":\" 0 invalid
  StrCpy $0 "$INSTDIR" 3
  System::Call 'kernel32::GetDriveTypeW(w r0) i.r1'
  StrCmp $1 2 local
  StrCmp $1 3 0 invalid
  local:
  ; Normalize lexically even for a new directory that has not been created yet.
  System::Call 'kernel32::GetFullPathNameW(w "$INSTDIR", i 260, w .r0, p 0) i.r1'
  IntCmp $1 0 invalid invalid
  StrCmp $0 "$INSTDIR" 0 invalid
  ancestor:
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r1 ?e'
  Pop $2
  IntCmp $1 -1 missing
  IntOp $1 $1 & 0x410
  IntCmp $1 16 parent invalid invalid
  missing:
  !if "${PREFIX}" == ""
    StrCmp $2 2 parent
    StrCmp $2 3 parent
  !endif
  Goto invalid
  parent:
  ${GetParent} "$0" $0
  StrLen $1 "$0"
  IntCmp $1 2 valid invalid ancestor
  valid:
  ClearErrors
  Return
  invalid:
  SetErrors
FunctionEnd

; Validate the directory and the marker itself. Never read a symlink target.
Function ${PREFIX}CheckDataOwner
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\data") i.r0'
  IntOp $0 $0 & 0x410
  IntCmp $0 16 +1 invalid invalid
  StrCpy $3 0
  ; New installs use the CLI-Manager marker. The FarDock marker is accepted
  ; only as a read-only migration source; its bytes are verified before use.
  IfFileExists "$INSTDIR\data\${MARKER}" current_marker
  Goto legacy_marker
  current_marker:
  StrCpy $0 "$INSTDIR\data\${MARKER}"
  StrCpy $1 "${INSTALL_ID}"
  Call ${PREFIX}CheckOwnerMarker
  IfErrors current_marker_alt
  StrCpy $3 1
  Goto legacy_marker
  current_marker_alt:
  ClearErrors
  StrCpy $0 "$INSTDIR\data\${MARKER}"
  StrCpy $1 "${APP}"
  Call ${PREFIX}CheckOwnerMarker
  IfErrors invalid
  StrCpy $3 1
  legacy_marker:
  IfFileExists "$INSTDIR\data\${LEGACY_MARKER}" legacy_present
  Goto marker_done
  legacy_present:
  StrCpy $0 "$INSTDIR\data\${LEGACY_MARKER}"
  StrCpy $1 "${LEGACY_INSTALL_ID}"
  Call ${PREFIX}CheckOwnerMarker
  IfErrors invalid
  StrCpy $3 1
  marker_done:
  StrCmp $3 1 0 invalid
  ClearErrors
  Return
  invalid:
  SetErrors
FunctionEnd

; $0 is the marker path and $1 is its exact expected owner text.
Function ${PREFIX}CheckOwnerMarker
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r2'
  IntOp $2 $2 & 0x410
  IntCmp $2 0 +1 invalid invalid
  ; OPEN_EXISTING, FILE_FLAG_OPEN_REPARSE_POINT: read the marker itself.
  System::Call 'kernel32::CreateFileW(w r0, i 0x80000000, i 0, p 0, i 3, i 0x200000, p 0) p.r2'
  StrCmp $2 -1 invalid
  ClearErrors
  FileSeek $2 0 END $4
  FileSeek $2 0 SET
  FileRead $2 $5
  FileClose $2
  IfErrors invalid
  StrLen $6 "$1"
  StrCmp $4 $6 0 invalid
  StrCmpS $5 "$1" 0 invalid
  ClearErrors
  Return
  invalid:
  SetErrors
FunctionEnd
!macroend
!insertmacro DirectoryChecks ""
!insertmacro DirectoryChecks "un."

; $2 is the entry name. Keep the running installer (even if renamed) and
; versioned CLI-Manager packages. None of these files are installed or removed.
Function CheckSetupFile
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\$2") i.r0'
  IntOp $0 $0 & 0x410
  IntCmp $0 0 +1 reject reject
  StrCmp $2 "${EXE_NAME}" reject
  StrCmp $2 "uninstall.exe" reject
  StrCmp $2 "THIRD-PARTY-NOTICES.txt" reject
  StrCmp $2 "marketplace.json" reject
  StrCmp "$INSTDIR\$2" "$EXEPATH" accept
  StrCpy $0 $2 "" -10
  StrCmp $0 "-setup.exe" 0 reject
  ${GetFileVersion} "$INSTDIR\$2" $0
  IfErrors reject
  ; VIProductVersion adds a fourth component to the three-part package version.
  StrCpy $3 $0 "" -2
  StrCmp $3 ".0" 0 reject
  StrCpy $0 $0 -2
  StrCmp $2 "CLI-Manager_$0_x64-setup.exe" accept
  StrCmp $2 "CLI-Manager_$0_x64-dev-setup.exe" accept
  reject:
  SetErrors
  Return
  accept:
  ClearErrors
FunctionEnd

; A fresh install can reuse a retained data folder, not an unrelated project.
; Before removing the marker, the same check protects any undeleted children.
!macro CheckContents DIR ALLOWED ALLOWED2 ALLOW_SETUP FAILURE
  ClearErrors
  FindFirst $1 $2 "${DIR}\*.*"
  IfErrors ${FAILURE}
  contents_loop:
    StrCmp $2 "" contents_done
    StrCmp $2 "." contents_next
    StrCmp $2 ".." contents_next
    StrCmpS $2 "${ALLOWED}" contents_next
    StrCmpS $2 "${ALLOWED2}" contents_next
    !if ${ALLOW_SETUP} == 1
      Call CheckSetupFile
      IfErrors 0 contents_next
      FindClose $1
      MessageBox MB_ICONSTOP|MB_OK "$(OtherFile)" /SD IDOK
      Abort
    !else
      FindClose $1
      Goto ${FAILURE}
    !endif
    contents_next:
    FindNext $1 $2
    Goto contents_loop
  contents_done:
  FindClose $1
  ClearErrors
!macroend

!macro CheckPayload PATH
  System::Call 'kernel32::GetFileAttributesW(w "${PATH}") i.r0 ?e'
  Pop $1
  ${If} $0 == -1
    StrCmp $1 2 +1 conflict
  ${Else}
    IntOp $0 $0 & 0x410
    IntCmp $0 0 +1 conflict conflict
  ${EndIf}
!macroend

Section
  ; Recheck after directory selection, including silent and /D installs.
  Call CheckInstallationPath
  IfErrors conflict
  ReadRegStr $0 HKCU "${REGKEY}" "InstallLocation"
  ; Only reconcile the legacy key when this run is actually upgrading its
  ; location. Verify both current and legacy registrations before mutating.
  ${If} $LegacyFound == 1
  ${AndIf} $ExistingDir == $LegacyDir
    ReadRegStr $1 HKCU "${LEGACY_REGKEY}" "InstallLocation"
    StrCmp $ExistingDir $1 0 conflict
    ${If} $0 != ""
      StrCmp $ExistingDir $0 0 conflict
    ${EndIf}
  ${Else}
    StrCmp $ExistingDir $0 0 conflict
    ${If} $ExistingDir == ""
      ReadRegStr $1 HKCU "${LEGACY_REGKEY}" "InstallLocation"
      StrCmp $1 "" 0 conflict
    ${EndIf}
  ${EndIf}
  StrCmp $ExistingDir "" +2
  StrCmp $ExistingDir $INSTDIR 0 conflict
  ClearErrors
  CreateDirectory "$INSTDIR"
  IfErrors conflict
  Call CheckInstallationPath
  IfErrors conflict
  StrCmp $ExistingDir "" 0 upgrade
  !insertmacro CheckContents "$INSTDIR" "data" "" 1 conflict
  Goto data
  upgrade:
  ; Upgrades must not redirect writes through a replaced program or shortcut.
  !insertmacro CheckPayload "$INSTDIR\${EXE_NAME}"
  !insertmacro CheckPayload "$INSTDIR\uninstall.exe"
  !insertmacro CheckPayload "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  !insertmacro CheckPayload "$INSTDIR\marketplace.json"
  ; Older installers did not own this name. Never replace a pre-existing user file.
  IfFileExists "$INSTDIR\marketplace.json" 0 data
  ReadRegDWORD $0 HKCU "${REGKEY}" "MarketPayload"
  ${If} $0 != 1
  ${AndIf} $LegacyFound == 1
    ReadRegDWORD $0 HKCU "${LEGACY_REGKEY}" "MarketPayload"
  ${EndIf}
  StrCmp $0 1 0 conflict
  data:
  ClearErrors
  CreateDirectory "$INSTDIR\data"
  IfErrors conflict
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\data") i.r0'
  IntOp $0 $0 & 0x410
  IntCmp $0 16 +1 conflict conflict
  System::Call 'shlwapi::PathIsDirectoryEmptyW(w "$INSTDIR\data") i.r0'
  IntCmp $0 0 verify
  ; CREATE_NEW prevents following/truncating an existing file at the marker path.
  System::Call 'kernel32::CreateFileW(w "$INSTDIR\data\${MARKER}", i 0x40000000, i 0, p 0, i 1, i 0x80, p 0) p.r1'
  StrCmp $1 -1 conflict
  ClearErrors
  FileWrite $1 "${INSTALL_ID}"
  FileClose $1
  IfErrors conflict
  verify:
  Call CheckDataOwner
  IfErrors conflict ready
  conflict:
  MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
  Abort
  ready:
  SetOutPath "$INSTDIR"
  SetOverwrite on
  Call EnsureClosed
  Call CheckInstallationPath
  IfErrors conflict
  Call CheckDataOwner
  IfErrors conflict
  StrCmp $Reinstall 1 0 write
  Call RemovePrevious
  IfErrors conflict
  Call CheckInstallationPath
  IfErrors conflict
  Call CheckDataOwner
  IfErrors conflict
  write:
  ClearErrors
  File /oname=${EXE_NAME} "${EXE}"
  File /oname=THIRD-PARTY-NOTICES.txt "${NOTICES}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  IfErrors conflict
  ; Replace the directory entry instead of truncating a possibly hard-linked file.
  GetTempFileName $R0 "$INSTDIR"
  IfErrors conflict
  File "/oname=$R0" "${MARKET}"
  IfErrors market_failed
  System::Call 'kernel32::MoveFileExW(w "$R0", w "$INSTDIR\marketplace.json", i 9) i.r1'
  StrCmp $1 0 market_failed market_ready
  market_failed:
  Delete "$R0"
  Goto conflict
  market_ready:
  WriteRegDWORD HKCU "${REGKEY}" "MarketPayload" 1
  WriteRegStr HKCU "${REGKEY}" "DisplayName" "${DISPLAY_NAME}"
  WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\${EXE_NAME}"
  WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
  IfErrors conflict
  ; Re-register as CLI-Manager only after a same-folder legacy migration.
  ; A separate legacy install and its registration must remain untouched.
  ${If} $LegacyFound == 1
  ${AndIf} $INSTDIR == $LegacyDir
    DeleteRegKey HKCU "${LEGACY_REGKEY}"
  ${EndIf}
  Call RegisterIntegration
  ${If} $Passive == 1
  ${OrIf} ${Silent}
    Call DesktopLink
    ${If} $RunAfter == 1
      Call RunApp
    ${EndIf}
    SetAutoClose true
  ${EndIf}
SectionEnd

; Do not descend into junctions or symbolic links. Keep the ownership marker
; until a final enumeration confirms that every other child was removed.
Function un.RemoveDataTree
  Exch $0
  Push $1
  Push $2
  Push $3
  System::Call 'kernel32::GetFileAttributesW(w r0) i.r3'
  IntOp $3 $3 & 0x410
  IntCmp $3 16 +1 done done
  ClearErrors
  FindFirst $1 $2 "$0\*.*"
  IfErrors done
  loop:
    StrCmp $2 "" close
    StrCmp $2 "." next
    StrCmp $2 ".." next
    ; Win32 strips trailing dots and spaces; never descend through such aliases.
    StrCpy $3 $2 1 -1
    StrCmp $3 "." next
    StrCmp $3 " " next
    StrCmp "$0\$2" "$INSTDIR\data\${MARKER}" next
    StrCmp "$0\$2" "$INSTDIR\data\${LEGACY_MARKER}" next
    StrLen $3 "$0\$2"
    IntCmp $3 1000 next +1 next
    System::Call 'kernel32::GetFileAttributesW(w "$0\$2") i.r3'
    IntOp $3 $3 & 0x410
    IntCmp $3 0 file
    IntCmp $3 16 directory next next
    file:
    Delete "$0\$2"
    Goto next
    directory:
    Push "$0\$2"
    Call un.RemoveDataTree
    next:
    FindNext $1 $2
    Goto loop
  close:
  FindClose $1
  StrCmp $0 "$INSTDIR\data" done
  RMDir "$0"
  done:
  Pop $3
  Pop $2
  Pop $1
  Pop $0
FunctionEnd

Function un.FinishDataRemoval
  Call un.CheckInstallationPath
  IfErrors retained
  Call un.CheckDataOwner
  IfErrors retained
  !insertmacro CheckContents "$INSTDIR\data" "${MARKER}" "${LEGACY_MARKER}" 0 retained
  Delete "$INSTDIR\data\${MARKER}"
  Delete "$INSTDIR\data\${LEGACY_MARKER}"
  RMDir "$INSTDIR\data"
  IfErrors retained
  Return
  retained:
  MessageBox MB_OK|MB_ICONEXCLAMATION "$(Kept)" /SD IDOK
FunctionEnd

Section "Uninstall"
  SetRegView 64
  StrCpy $LegacyFound 0
  ReadRegStr $ExistingDir HKCU "${REGKEY}" "InstallLocation"
  ${If} $ExistingDir != "$INSTDIR"
    ReadRegStr $0 HKCU "${LEGACY_REGKEY}" "InstallLocation"
    ${If} $0 == "$INSTDIR"
      StrCpy $ExistingDir $0
      StrCpy $LegacyFound 1
    ${EndIf}
  ${EndIf}
  StrCmp $ExistingDir "$INSTDIR" 0 conflict
  Call un.CheckInstallationPath
  IfErrors conflict
  Call un.EnsureClosed
  Call un.CheckInstallationPath
  IfErrors conflict
  SetOutPath "$TEMP"
  ClearErrors
  Delete "$INSTDIR\${EXE_NAME}"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "$(Busy)" /SD IDOK
    Abort
  ${EndIf}
  Call un.CheckDataOwner
  IfErrors keep
  StrCmp $Update 1 keep
  StrCmp $DeleteData 1 0 keep
  Call un.CheckInstallationPath
  IfErrors conflict
  Call un.CheckDataOwner
  IfErrors keep
  Push "$INSTDIR\data"
  Call un.RemoveDataTree
  Call un.FinishDataRemoval
  keep:
  Call un.CheckInstallationPath
  IfErrors conflict
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  ReadRegDWORD $0 HKCU "${REGKEY}" "MarketPayload"
  ${If} $0 != 1
  ${AndIf} $LegacyFound == 1
    ReadRegDWORD $0 HKCU "${LEGACY_REGKEY}" "MarketPayload"
  ${EndIf}
  StrCmp $0 1 0 market_kept
  System::Call 'kernel32::GetFileAttributesW(w "$INSTDIR\marketplace.json") i.r0'
  IntOp $0 $0 & 0x410
  IntCmp $0 0 +1 market_kept market_kept
  Delete "$INSTDIR\marketplace.json"
  market_kept:
  Delete "$INSTDIR\uninstall.exe"
  Call un.RemoveIntegration
  ReadRegStr $0 HKCU "${REGKEY}" "InstallLocation"
  ${If} $0 == "$INSTDIR"
    DeleteRegKey HKCU "${REGKEY}"
  ${EndIf}
  ReadRegStr $0 HKCU "${LEGACY_REGKEY}" "InstallLocation"
  ${If} $0 == "$INSTDIR"
    DeleteRegKey HKCU "${LEGACY_REGKEY}"
  ${EndIf}
  ; Unknown files outside data always remain.
  RMDir "$INSTDIR"
  SetAutoClose true
  Goto done
  conflict:
  MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
  Abort
  done:
SectionEnd
