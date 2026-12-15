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

!ifdef DEV
  !define APP "FarDock Dev"
!else
  !define APP "FarDock"
!endif
!define REGKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APP}"
!define APPDIR "$LOCALAPPDATA\Programs\${APP}"
!define LINK "$SMPROGRAMS\${APP}.lnk"
!define MUI_ICON "..\assets\fardock.ico"
!define MUI_UNICON "..\assets\fardock.ico"
Name "${APP} ${VERSION}"
InstallDir "${APPDIR}"
OutFile "${OUTPUT}"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APP}"
VIAddVersionKey "FileDescription" "${APP} Setup"
VIAddVersionKey "LegalCopyright" "FarDock contributors"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"

!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"
!insertmacro MUI_LANGUAGE "SimpChinese"

LangString Unsupported ${LANG_ENGLISH} "This package requires 64-bit Windows."
LangString Unsupported ${LANG_SIMPCHINESE} "此安装包需要 64 位 Windows。"
LangString Conflict ${LANG_ENGLISH} "The installation location or shortcut is not owned by this installation. No files were changed."
LangString Conflict ${LANG_SIMPCHINESE} "安装目录或快捷方式不属于当前安装，未更改文件。"
LangString Busy ${LANG_ENGLISH} "Cannot replace FarDock. Close the running application and try again."
LangString Busy ${LANG_SIMPCHINESE} "无法更新 FarDock 文件，请退出应用后重试。"

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "$(Unsupported)" /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  ; Always use the current user's fixed directory, even with /D.
  StrCpy $INSTDIR "${APPDIR}"
  ReadRegStr $0 HKCU "${REGKEY}" "InstallLocation"
  StrCmp $0 "$INSTDIR" done
  IfFileExists "$INSTDIR\*.*" conflict
  IfFileExists "${LINK}" conflict done
  conflict:
    MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
    Abort
  done:
FunctionEnd

Section
  SetOutPath "$INSTDIR"
  SetOverwrite on
  IfFileExists "$INSTDIR\fardock.exe" 0 install
  ClearErrors
  FileOpen $1 "$INSTDIR\fardock.exe" a
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "$(Busy)" /SD IDOK
    Abort
  ${EndIf}
  FileClose $1
  install:
  File /oname=fardock.exe "${EXE}"
  File /oname=THIRD-PARTY-NOTICES.txt "${NOTICES}"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "${LINK}" "$INSTDIR\fardock.exe"
  WriteRegStr HKCU "${REGKEY}" "DisplayName" "${APP}"
  WriteRegStr HKCU "${REGKEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${REGKEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${REGKEY}" "DisplayIcon" "$INSTDIR\fardock.exe"
  WriteRegStr HKCU "${REGKEY}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegDWORD HKCU "${REGKEY}" "NoModify" 1
  WriteRegDWORD HKCU "${REGKEY}" "NoRepair" 1
SectionEnd

Section "Uninstall"
  SetRegView 64
  ReadRegStr $0 HKCU "${REGKEY}" "InstallLocation"
  ${If} $0 != "$INSTDIR"
  ${OrIf} $INSTDIR != "${APPDIR}"
    MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
    Abort
  ${EndIf}
  ClearErrors
  Delete "$INSTDIR\fardock.exe"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP|MB_OK "$(Busy)" /SD IDOK
    Abort
  ${EndIf}
  Delete "$INSTDIR\THIRD-PARTY-NOTICES.txt"
  Delete "$INSTDIR\uninstall.exe"
  Delete "${LINK}"
  DeleteRegKey HKCU "${REGKEY}"
  ; No recursive removal: keep user settings and any unrecognized files.
  RMDir "$INSTDIR"
SectionEnd
