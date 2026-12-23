; Versions before 0.3 had another installer. This one takes over its folder, so shortcuts and
; taskbar pins stay valid, and removes the old files. The user's data in %APPDATA% is not touched.
!ifndef OLD_ID
  !define OLD_ID "f8be96bf-b370-5f25-8cdb-59a83f8c7b69"
!endif

!macro NSIS_HOOK_PREINSTALL
  ReadRegStr $R8 HKCU "Software\${OLD_ID}" "InstallLocation"
  ${If} $R8 != ""
  ${AndIf} ${FileExists} "$R8\Uninstall Tesseract.exe"
    ClearErrors
    ${GetOptions} $InstallerArgs "--updated" $R9
    ${IfNot} ${Errors}
      ; The old app started this and is closing.
      Sleep 1500
    ${EndIf}
    !insertmacro CheckIfAppIsRunning "$R8\Tesseract.exe" "${PRODUCTNAME}"

    StrCpy $R7 "--updated"
    ${If} ${Silent}
      ; An update: keep the shortcuts there are, and make no new ones.
      StrCpy $R7 "--updated --keep-shortcuts"
      StrCpy $UpdateMode 1
    ${EndIf}
    ; It cannot delete itself, so a copy runs. With --updated it puts everything back if a file is in use.
    InitPluginsDir
    SetOutPath $PLUGINSDIR
    CopyFiles /SILENT "$R8\Uninstall Tesseract.exe" "$PLUGINSDIR\old-uninstaller.exe"
    ClearErrors
    ExecWait '"$PLUGINSDIR\old-uninstaller.exe" /S /KEEP_APP_DATA /currentuser $R7 _?=$R8' $R9
    ${If} ${Errors}
    ${OrIf} $R9 != 0
      MessageBox MB_ICONSTOP "The old version could not be removed. Close Tesseract and try again." /SD IDOK
      Abort
    ${EndIf}
    ; The empty folder made for the usual place.
    ${If} $INSTDIR != $R8
      RMDir "$INSTDIR"
    ${EndIf}
    StrCpy $INSTDIR $R8
    SetOutPath $INSTDIR
  ${EndIf}
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Old versions ask for a restart in their own way.
  ClearErrors
  ${GetOptions} $InstallerArgs "--force-run" $R9
  ${IfNot} ${Errors}
    nsis_tauri_utils::RunAsUser "$INSTDIR\${MAINBINARYNAME}.exe" ""
  ${EndIf}
!macroend
