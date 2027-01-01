; Shared per-user product identity, with no process termination or profile removal.
!include FileFunc.nsh

!if "${APP_GUID}" != "${CMB_EXPECTED_GUID}"
  !error "Unexpected Windows product registration key"
!endif

!macro CmbStop code reason
  MessageBox MB_OK|MB_ICONSTOP "${reason}" /SD IDOK
  SetErrorLevel ${code}
  Quit
!macroend

!macro CmbTransaction action
  InitPluginsDir
  ClearErrors
  File "/oname=$PLUGINSDIR\windows-setup.exe" "${CMB_SETUP_TOOL}"
  ${If} ${Errors}
    !insertmacro CmbStop 32 "Unable to extract the Windows installation tool."
  ${EndIf}
  ClearErrors
  ExecWait '"$PLUGINSDIR\windows-setup.exe" ${action} "${APP_GUID}" "${VERSION}" "${CMB_PAYLOAD}"' $R0
  ${If} ${Errors}
  ${OrIf} $R0 != 0
    !insertmacro CmbStop 33 "Could not verify the installation. Close the app and check the installed files. For an interrupted exchange run this Setup with --bridge-recover."
  ${EndIf}
!macroend

!macro customInstall
  !insertmacro CmbTransaction register
!macroend

!macro customInit
  ; Evergreen WebView2 uses the 32-bit registry view on x64 Windows.
  SetRegView 32
  ReadRegStr $R1 HKLM "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${If} $R1 == ""
  ${OrIf} $R1 == "0.0.0.0"
    ReadRegStr $R1 HKCU "SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}" "pv"
  ${EndIf}
  SetRegView 64
  ${If} $R1 == ""
  ${OrIf} $R1 == "0.0.0.0"
    !insertmacro CmbStop 21 "Install Microsoft Edge WebView2 Runtime before installing Codex Mobile Bridge."
  ${EndIf}

  ; Handle explicit switches before the generic installer can run an old
  ; uninstaller. Paths and the selected user come solely from registration.
  ${GetParameters} $R1
  StrCpy $R5 ""
  ${If} $R1 == "--bridge-upgrade"
  ${OrIf} $R1 == "/S --bridge-upgrade"
    StrCpy $R5 "upgrade"
  ${ElseIf} $R1 == "--bridge-migrate"
  ${OrIf} $R1 == "/S --bridge-migrate"
    StrCpy $R5 "migrate"
  ${ElseIf} $R1 == "--bridge-rollback"
  ${OrIf} $R1 == "/S --bridge-rollback"
    StrCpy $R5 "rollback"
  ${ElseIf} $R1 == "--bridge-recover"
  ${OrIf} $R1 == "/S --bridge-recover"
    StrCpy $R5 "recover"
  ${ElseIf} $R1 == "--bridge-auto-upgrade"
  ${OrIf} $R1 == "/S --bridge-auto-upgrade"
    StrCpy $R5 "auto-upgrade"
  ${ElseIf} $R1 == ""
    ReadRegStr $R2 HKCU "${INSTALL_REGISTRY_KEY}" InstallLocation
    ReadRegStr $R3 HKCU "${UNINSTALL_REGISTRY_KEY}" UninstallString
    ${If} $R2 != ""
    ${OrIf} $R3 != ""
      StrCpy $R5 "auto-upgrade"
    ${EndIf}
  ${EndIf}
  ${If} $R5 != ""
    ${IfNot} ${Silent}
      ${If} $R5 == "migrate"
        MessageBox MB_OKCANCEL|MB_DEFBUTTON2 "Migrate Codex Mobile Bridge to the Rust desktop?$\r$\nClose the desktop app and stop its gateway first. The new desktop uses a separate profile and supports its embedded gateway. Setup keeps the original files for rollback." IDOK cmb_confirmed
        SetErrorLevel 34
        Quit
      ${EndIf}
      MessageBox MB_OKCANCEL|MB_DEFBUTTON2 "Codex Mobile Bridge - $R5$\r$\nClose the desktop app before continuing. The current installation will be backed up." IDOK cmb_confirmed
      SetErrorLevel 34
      Quit
      cmb_confirmed:
    ${EndIf}
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    ${If} $R5 == "upgrade"
    ${OrIf} $R5 == "migrate"
    ${OrIf} $R5 == "auto-upgrade"
      File "/oname=$PLUGINSDIR\app-64.7z" "${APP_64}"
      SetOutPath "$PLUGINSDIR\payload"
      Nsis7z::Extract "$PLUGINSDIR\app-64.7z"
      File "/oname=${UNINSTALL_FILENAME}" "${UNINSTALLER_OUT_FILE}"
      SetOutPath "$PLUGINSDIR"
    ${EndIf}
    !insertmacro CmbTransaction $R5
    ${IfNot} ${Silent}
      MessageBox MB_OK "Codex Mobile Bridge installation updated."
    ${EndIf}
    SetErrorLevel 0
    Quit
  ${EndIf}
!macroend

; Reject reparse points from each resource directory through the installation
; root and all of its parents. Missing directories are valid on first install.
!macro CmbCheckInstallBranch Branch
  StrCpy $R6 "$INSTDIR\${Branch}"
  ${DoWhile} $R6 != ""
    System::Call 'kernel32::GetFileAttributesW(w "$R6") i.r7 ?e'
    Pop $8
    ${If} $7 == -1
      ${If} $8 != 2
      ${AndIf} $8 != 3
        !insertmacro CmbStop 22 "Unable to verify the installation location."
      ${EndIf}
    ${Else}
      IntOp $7 $7 & 0x410
      ${If} $7 != 16
        !insertmacro CmbStop 23 "Choose a directory without links."
      ${EndIf}
    ${EndIf}
    ${GetParent} "$R6" $R6
  ${Loop}
!macroend

!macro CmbCheckInstallPath
  !insertmacro CmbCheckInstallBranch "resources\remote\bridge-remote-linux-x64"
  !insertmacro CmbCheckInstallBranch "resources\codex\bridge-codex-hosted-windows-x64"
  !insertmacro CmbCheckInstallBranch "resources\vnt"
!macroend

!macro customCheckAppRunning
  ${nsProcess::FindProcess} "${CMB_RUNNING_EXE}" $R1
  ${nsProcess::Unload}
  ; nsProcess 603 means no matching process. All other results stop setup.
  ${If} $R1 != 603
    !insertmacro CmbStop 24 "Close Codex Mobile Bridge before continuing."
  ${EndIf}
  !ifndef BUILD_UNINSTALLER
    !insertmacro CmbCheckInstallPath
    ${If} $installMode != "CurrentUser"
      !insertmacro CmbStop 25 "Install for the current user only."
    ${EndIf}
    ; Never invoke a previous product uninstaller for an unverified upgrade.
    ReadRegStr $R1 HKCU "${INSTALL_REGISTRY_KEY}" InstallLocation
    ReadRegStr $R2 HKCU "${UNINSTALL_REGISTRY_KEY}" UninstallString
    ReadRegStr $R3 HKLM "${INSTALL_REGISTRY_KEY}" InstallLocation
    ReadRegStr $R4 HKLM "${UNINSTALL_REGISTRY_KEY}" UninstallString
    ${If} $R1 != ""
    ${OrIf} $R2 != ""
    ${OrIf} $R3 != ""
    ${OrIf} $R4 != ""
      !insertmacro CmbStop 26 "An installation is already registered. Use the verified upgrade transaction."
    ${EndIf}
    ClearErrors
    FindFirst $R1 $R2 "$INSTDIR\*.*"
    ${If} ${Errors}
      ${If} ${FileExists} "$INSTDIR\."
        !insertmacro CmbStop 27 "Unable to inspect the installation directory."
      ${EndIf}
      StrCpy $R2 ""
    ${EndIf}
    ${DoWhile} $R2 != ""
      ${If} $R2 != "."
      ${AndIf} $R2 != ".."
        FindClose $R1
        !insertmacro CmbStop 28 "Choose an empty installation directory."
      ${EndIf}
      FindNext $R1 $R2
    ${Loop}
    FindClose $R1
    ClearErrors
  !endif
!macroend

!macro customUnInit
  ${GetParameters} $R1
  ClearErrors
  ${GetOptions} $R1 "--delete-app-data" $R2
  ${IfNot} ${Errors}
    !insertmacro CmbStop 29 "Application profiles are preserved on uninstall."
  ${EndIf}
  ClearErrors
!macroend

!macro customRemoveFiles
  !insertmacro CmbCheckInstallPath
  ReadRegStr $R1 HKCU "${INSTALL_REGISTRY_KEY}" InstallLocation
  ${If} $R1 != "$INSTDIR"
    !insertmacro CmbStop 30 "The installation location changed."
  ${EndIf}
  SetOutPath $TEMP
  ClearErrors
  Delete "$INSTDIR\${APP_EXECUTABLE_FILENAME}"
  Delete "$INSTDIR\LICENSE"
  Delete "$INSTDIR\NOTICE"
  Delete "$INSTDIR\README.md"
  Delete "$INSTDIR\resources\remote\bridge-remote-linux-x64\bridge-remote"
  Delete "$INSTDIR\resources\remote\bridge-remote-linux-x64\bridge-remote.manifest.json"
  Delete "$INSTDIR\resources\codex\bridge-codex-hosted-windows-x64\bridge-codex-hosted.exe"
  Delete "$INSTDIR\resources\codex\bridge-codex-hosted-windows-x64\bridge-codex-hosted.manifest.json"
  Delete "$INSTDIR\resources\vnt\bridge-vnt.exe"
  Delete "$INSTDIR\resources\vnt\bridge-vnt.sha256"
  Delete "$INSTDIR\resources\vnt\VNT-Apache-2.0.txt"
  Delete "$INSTDIR\resources\vnt\Bridge-VNT-LICENSE.txt"
  Delete "$INSTDIR\resources\vnt\bridge-vnt-source.tar.gz"
  ${If} ${Errors}
    !insertmacro CmbStop 31 "Unable to remove the program files. Close the app and retry."
  ${EndIf}
  ReadRegStr $R1 HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCT_FILENAME}"
  ${If} $R1 == '"$INSTDIR\${APP_EXECUTABLE_FILENAME}" --login-startup'
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "${PRODUCT_FILENAME}"
  ${EndIf}
  Delete "$INSTDIR\${UNINSTALL_FILENAME}"
  RMDir "$INSTDIR\resources\remote\bridge-remote-linux-x64"
  RMDir "$INSTDIR\resources\remote"
  RMDir "$INSTDIR\resources\codex\bridge-codex-hosted-windows-x64"
  RMDir "$INSTDIR\resources\codex"
  RMDir "$INSTDIR\resources\vnt"
  RMDir "$INSTDIR\resources"
  RMDir "$INSTDIR"
!macroend
