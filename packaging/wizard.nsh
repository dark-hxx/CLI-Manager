; Both interactive and silent entry points use the same registered location.
LangString RunLabel ${LANG_ENGLISH} "Run ${APP}"
LangString RunLabel ${LANG_SIMPCHINESE} "立即运行 ${APP}"
LangString DesktopLabel ${LANG_ENGLISH} "Create a desktop shortcut"
LangString DesktopLabel ${LANG_SIMPCHINESE} "创建桌面快捷方式"
LangString Installed ${LANG_ENGLISH} "${APP} is already installed"
LangString Installed ${LANG_SIMPCHINESE} "检测到已安装的 ${APP}"
LangString VersionPair ${LANG_ENGLISH} "Installed: $InstalledVersion     Setup: ${VERSION}"
LangString VersionPair ${LANG_SIMPCHINESE} "当前版本：$InstalledVersion     安装版本：${VERSION}"
LangString Repair ${LANG_ENGLISH} "Repair or reinstall ${APP} (keep data)"
LangString Repair ${LANG_SIMPCHINESE} "修复或重新安装 ${APP}，保留数据"
LangString Remove ${LANG_ENGLISH} "Uninstall ${APP}"
LangString Remove ${LANG_SIMPCHINESE} "卸载 ${APP}"
LangString Upgrade ${LANG_ENGLISH} "Upgrade ${APP} in place (keep data)"
LangString Upgrade ${LANG_SIMPCHINESE} "升级现有版本，保留数据"
LangString Reinstall ${LANG_ENGLISH} "Uninstall first, then reinstall in the same folder (keep data)"
LangString Reinstall ${LANG_SIMPCHINESE} "先卸载旧版，再安装到原目录，保留数据"
LangString Downgrade ${LANG_ENGLISH} "Install the older version (keep data)"
LangString Downgrade ${LANG_SIMPCHINESE} "降级安装，保留数据"
LangString Warning ${LANG_ENGLISH} "An older version may not read newer data. Back up your data first. Continue?"
LangString Warning ${LANG_SIMPCHINESE} "旧版本可能无法读取新版本的数据。请先备份数据。确定继续降级吗？"
LangString Reset ${LANG_ENGLISH} "Also delete all data in this installation's data folder"
LangString Reset ${LANG_SIMPCHINESE} "同时删除本次安装的 data 文件夹及其中的全部数据"
LangString DetailsData ${LANG_ENGLISH} "Includes projects and provider settings, indexes and recovery backups. Deletion cannot be undone. Leave unchecked to keep data."
LangString DetailsData ${LANG_SIMPCHINESE} "包括项目配置、供应商、历史索引和恢复备份。删除后无法撤销。如需保留数据，请勿勾选。"
LangString RemoveFrom ${LANG_ENGLISH} "Remove ${APP} from this folder:"
LangString RemoveFrom ${LANG_SIMPCHINESE} "将从以下目录卸载 ${APP}："

!macro Flag ARG VAR
  ClearErrors
  ${GetOptions} $CMDLINE "/${ARG}" $0
  ${IfNot} ${Errors}
  ${AndIf} $0 == ""
    StrCpy ${VAR} 1
  ${EndIf}
  ClearErrors
!macroend

Function SelectDrive
  StrCpy $0 $WINDIR 3
  StrCmp $9 $0 skip
  System::Call 'kernel32::GetDiskFreeSpaceExW(w r9, *l .r1, p 0, p 0)i.r2'
  StrCmp $2 0 skip
  ; Use the largest available fixed drive as fallback, not the first letter.
  System::Int64Op $1 > $R8
  Pop $2
  StrCmp $2 1 0 skip
  StrCpy $R8 $1
  StrCpy $INSTDIR "$9${APP} (GPUI)"
  skip:
  Push ""
FunctionEnd

!macro Candidate KEY DIR
  ReadRegStr ${DIR} HKCU "${KEY}" "InstallLocation"
  ${If} ${DIR} == ""
    ClearErrors
    EnumRegValue $0 HKCU "${KEY}" 0
    IfErrors +2
    Goto invalid
  ${Else}
    ReadRegStr $0 HKCU "${KEY}" "DisplayVersion"
    StrCmp $0 "" invalid
    ${If} $ExistingDir != ""
    ${AndIf} $ExistingDir != ${DIR}
      StrCpy $LegacyDir ${DIR}
      MessageBox MB_ICONSTOP|MB_OK "$(MultipleInstalls)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
    ; A registration alone does not authorize replacing existing files.
    StrCpy $INSTDIR ${DIR}
    Call CheckInstallationPath
    IfErrors invalid
    Call CheckDataOwner
    IfErrors invalid
    ${If} $ExistingDir == ""
      StrCpy $ExistingDir ${DIR}
      StrCpy $Registration "${KEY}"
    ${EndIf}
  ${EndIf}
!macroend

Function DetectInstall
  Push $INSTDIR
  StrCpy $ExistingDir ""
  StrCpy $Registration ""
  StrCpy $ClassicDir ""
  StrCpy $SharedDir ""
  !insertmacro Candidate "${REGKEY}" $R7
  !insertmacro Candidate "${LEGACY_REGKEY}" $LegacyDir
  ; 1.5.15 shared its key with Tauri. Only GPUI wrote MarketPayload AND
  ; a verified data marker. Never take over the classic registration.
  ClearErrors
  ReadRegDWORD $0 HKCU "${SHARED_REGKEY}" "MarketPayload"
  ${IfNot} ${Errors}
    StrCmp $0 1 0 invalid
    !insertmacro Candidate "${SHARED_REGKEY}" $SharedDir
  ${Else}
    ReadRegStr $ClassicDir HKCU "${SHARED_REGKEY}" "InstallLocation"
    StrCpy $0 $ClassicDir 1
    StrCpy $1 $ClassicDir 1 -1
    ${If} $0 == '"'
    ${AndIf} $1 == '"'
      StrCpy $ClassicDir $ClassicDir -1 1
    ${EndIf}
    ${If} $ClassicDir != ""
      GetFullPathName $ClassicDir "$ClassicDir"
      StrCmp $ClassicDir $ExistingDir invalid
    ${EndIf}
  ${EndIf}
  Pop $INSTDIR
  ClearErrors
  Return
  invalid:
  MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
  SetErrorLevel 2
  Abort
FunctionEnd

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP|MB_OK "$(Unsupported)" /SD IDOK
    Abort
  ${EndIf}
  SetRegView 64
  !insertmacro Flag "P" $Passive
  !insertmacro Flag "UPDATE" $Update
  !insertmacro Flag "NS" $NoLinks
  !insertmacro Flag "R" $RunAfter
  Call DetectInstall
  ${If} $ExistingDir != ""
    ${If} $INSTDIR != ""
    ${AndIf} $INSTDIR != $ExistingDir
      MessageBox MB_ICONSTOP|MB_OK "$(Conflict)" /SD IDOK
      SetErrorLevel 2
      Abort
    ${EndIf}
    StrCpy $INSTDIR $ExistingDir
    ReadRegStr $InstalledVersion HKCU "$Registration" "DisplayVersion"
    ${VersionCompare} "${VERSION}" "$InstalledVersion" $Comparison
    ${If} $Comparison == 2
      ${If} ${Silent}
      ${OrIf} $Passive == 1
        SetErrorLevel 2
        Abort
      ${EndIf}
    ${EndIf}
    Return
  ${EndIf}
  StrCmp $INSTDIR "" 0 done
  StrCpy $0 $WINDIR 3
  StrCpy $1 $EXEDIR 3
  System::Call 'kernel32::GetDriveTypeW(w r1)i.r2'
  ${If} $2 == 3
  ${AndIf} $1 != $0
    StrCpy $INSTDIR "$1${APP} (GPUI)"
  ${Else}
    StrCpy $INSTDIR "$0${APP} (GPUI)"
    StrCpy $R8 0
    ${GetDrives} "HDD" SelectDrive
  ${EndIf}
  done:
FunctionEnd

Function SkipPassive
  StrCmp $Passive 1 0 +2
  Abort
FunctionEnd

Function DirectoryPage
  Call SkipPassive
  StrCmp $ExistingDir "" +2
  Abort
FunctionEnd

Function Maintenance
  Call SkipPassive
  StrCmp $ExistingDir "" 0 +2
  Abort
  !insertmacro MUI_HEADER_TEXT "$(Installed)" "$(VersionPair)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 4u 100% 31u "$INSTDIR"
  Pop $0
  StrCpy $1 "$(Reinstall)"
  ${If} $Comparison == 0
    StrCpy $0 "$(Repair)"
    StrCpy $1 "$(Remove)"
  ${ElseIf} $Comparison == 1
    StrCpy $0 "$(Upgrade)"
  ${Else}
    StrCpy $0 "$(Downgrade)"
  ${EndIf}
  ${NSD_CreateRadioButton} 0 39u 100% 19u "$0"
  Pop $0
  ${NSD_Check} $0
  ${NSD_CreateRadioButton} 0 64u 100% 22u "$1"
  Pop $Alternative
  ; Migrate in place first. The new uninstaller only owns the GPUI key.
  ${If} $Registration != "${REGKEY}"
    ShowWindow $Alternative ${SW_HIDE}
  ${EndIf}
  nsDialogs::Show
FunctionEnd

Function MaintenanceLeave
  StrCpy $Reinstall ""
  ${If} $Comparison == 2
    MessageBox MB_ICONEXCLAMATION|MB_YESNO|MB_DEFBUTTON2 "$(Warning)" IDYES +2
    Abort
  ${EndIf}
  ${NSD_GetState} $Alternative $0
  StrCmp $0 1 0 done
  ${If} $Comparison != 0
    StrCpy $Reinstall 1
    Return
  ${EndIf}
  Call CheckInstallationPath
  IfErrors failed
  Call CheckDataOwner
  IfErrors failed
  Call RemovePrevious
  IfErrors failed
  Quit
  failed:
  Abort
  done:
FunctionEnd

; Never execute a command from the registry or an older installation.
Function RemovePrevious
  InitPluginsDir
  ClearErrors
  WriteUninstaller "$PLUGINSDIR\maintenance.exe"
  IfErrors failed
  ${If} $Reinstall == 1
    ExecWait '"$PLUGINSDIR\maintenance.exe" /UPDATE _?=$INSTDIR' $0
  ${Else}
    ExecWait '"$PLUGINSDIR\maintenance.exe" _?=$INSTDIR' $0
  ${EndIf}
  IfErrors failed
  StrCmp $0 0 0 failed
  ReadRegStr $1 HKCU "${REGKEY}" "InstallLocation"
  StrCmp $1 "" 0 failed
  ClearErrors
  Return
  failed:
  SetErrors
FunctionEnd

Function FinishShow
  ${If} $Update == 1
  ${OrIf} $NoLinks == 1
    ${NSD_Uncheck} $mui.FinishPage.ShowReadme
    ShowWindow $mui.FinishPage.ShowReadme ${SW_HIDE}
  ${EndIf}
FunctionEnd

Function RunApp
  ClearErrors
  SetOutPath "$INSTDIR"
  Exec '"$INSTDIR\${EXE_NAME}"'
  IfErrors 0 +2
  MessageBox MB_ICONEXCLAMATION|MB_OK "$(Busy)" /SD IDOK
FunctionEnd

Function un.onInit
  SetRegView 64
  !insertmacro Flag "P" $Passive
  !insertmacro Flag "UPDATE" $Update
FunctionEnd

Function un.Confirm
  StrCmp $Update 1 skip
  StrCmp $Passive 1 skip
  !insertmacro MUI_HEADER_TEXT "$(Remove)" "$(RemoveFrom)"
  nsDialogs::Create 1018
  Pop $0
  ${NSD_CreateLabel} 0 4u 100% 32u "$INSTDIR"
  Pop $0
  ${NSD_CreateCheckbox} 0 42u 100% 19u "$(Reset)"
  Pop $DeleteChoice
  ${NSD_CreateLabel} 12u 66u 94% 48u "$(DetailsData)"
  Pop $0
  Call un.CheckInstallationPath
  IfErrors disable
  Call un.CheckDataOwner
  IfErrors disable
  Goto show
  disable:
  EnableWindow $DeleteChoice 0
  show:
  nsDialogs::Show
  Return
  skip:
  Abort
FunctionEnd

Function un.ConfirmLeave
  ${NSD_GetState} $DeleteChoice $DeleteData
FunctionEnd
