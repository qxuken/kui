Unicode true
RequestExecutionLevel user
Name "Kui"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\Kui"
Icon "${STAGE}\kui.ico"
UninstallIcon "${STAGE}\kui.ico"
SetCompressor /SOLID lzma
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Kui"
!define APP "Software\Classes\Applications\kui-desktop.exe"
!define LINKCMD '"$INSTDIR\kui-desktop.exe" --open-url "%1"'
!define PROTOCOL "Software\Classes\kui"
!define PROGID "Software\Classes\Kui.DocumentURL"
!define CAPS "Software\Kui\Capabilities"

!macro register EXT DESCRIPTION
  WriteRegStr HKCU "Software\Classes\Kui.${EXT}" "" "${DESCRIPTION}"
  WriteRegStr HKCU "Software\Classes\Kui.${EXT}\DefaultIcon" "" "$INSTDIR\kui.ico"
  WriteRegStr HKCU "Software\Classes\Kui.${EXT}\shell\open\command" "" '"$INSTDIR\kui-desktop.exe" "%1"'
  WriteRegStr HKCU "Software\Classes\.${EXT}\OpenWithProgids" "Kui.${EXT}" ""
  WriteRegStr HKCU "${APP}\SupportedTypes" ".${EXT}" ""
  WriteRegStr HKCU "${CAPS}\FileAssociations" ".${EXT}" "Kui.${EXT}"
  ReadRegStr $0 HKCR ".${EXT}" ""
  StrCmp $0 "" 0 +2
    WriteRegStr HKCU "Software\Classes\.${EXT}" "" "Kui.${EXT}"
!macroend

!macro unregister EXT
  ReadRegStr $0 HKCU "Software\Classes\.${EXT}" ""
  StrCmp $0 "Kui.${EXT}" 0 +2
    DeleteRegValue HKCU "Software\Classes\.${EXT}" ""
  DeleteRegValue HKCU "Software\Classes\.${EXT}\OpenWithProgids" "Kui.${EXT}"
  DeleteRegKey /ifempty HKCU "Software\Classes\.${EXT}\OpenWithProgids"
  DeleteRegKey /ifempty HKCU "Software\Classes\.${EXT}"
  DeleteRegKey HKCU "Software\Classes\Kui.${EXT}"
!macroend

Section
  SetRegView 64
  SetOutPath "$INSTDIR"
  File "${STAGE}\kui-desktop.exe"
  File "${STAGE}\kui.ico"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Kui.lnk" "$INSTDIR\kui-desktop.exe" "" "$INSTDIR\kui.ico"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Kui"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\kui.ico"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${APP}" "FriendlyAppName" "Kui"
  WriteRegStr HKCU "${APP}\DefaultIcon" "" "$INSTDIR\kui.ico"
  WriteRegStr HKCU "${APP}\shell\open\command" "" '"$INSTDIR\kui-desktop.exe" "%1"'
  WriteRegStr HKCU "${CAPS}" "ApplicationName" "Kui"
  WriteRegStr HKCU "${CAPS}" "ApplicationDescription" "Inspect performance traces and launch Kui apps"
  WriteRegStr HKCU "Software\RegisteredApplications" "Kui" "${CAPS}"
  WriteRegStr HKCU "${PROGID}" "" "URL:Kui document"
  WriteRegStr HKCU "${PROGID}" "URL Protocol" ""
  WriteRegStr HKCU "${PROGID}\shell\open\command" "" '${LINKCMD}'
  WriteRegStr HKCU "${CAPS}\URLAssociations" "kui" "Kui.DocumentURL"
  ; Leave an existing handler selected. Kui remains available in Default Apps.
  ReadRegStr $0 HKCR "kui\shell\open\command" ""
  StrCmp $0 "" 0 done
    WriteRegStr HKCU "${PROTOCOL}" "" "URL:Kui document"
    WriteRegStr HKCU "${PROTOCOL}" "URL Protocol" ""
    WriteRegStr HKCU "${PROTOCOL}\shell\open\command" "" '${LINKCMD}'
  done:
  !insertmacro register kuitrace "Kui performance trace"
  !insertmacro register kui "Kui application archive"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd

Section "Uninstall"
  SetRegView 64
  ReadRegStr $0 HKCU "${PROTOCOL}\shell\open\command" ""
  StrCmp $0 '${LINKCMD}' 0 keepScheme
    DeleteRegValue HKCU "${PROTOCOL}\shell\open\command" ""
    DeleteRegKey /ifempty HKCU "${PROTOCOL}\shell\open\command"
    DeleteRegKey /ifempty HKCU "${PROTOCOL}\shell\open"
    DeleteRegKey /ifempty HKCU "${PROTOCOL}\shell"
    DeleteRegValue HKCU "${PROTOCOL}" "URL Protocol"
    DeleteRegValue HKCU "${PROTOCOL}" ""
    DeleteRegKey /ifempty HKCU "${PROTOCOL}"
  keepScheme:
  DeleteRegKey HKCU "${PROGID}"
  !insertmacro unregister kuitrace
  !insertmacro unregister kui
  DeleteRegValue HKCU "Software\RegisteredApplications" "Kui"
  DeleteRegKey HKCU "${CAPS}"
  DeleteRegKey /ifempty HKCU "Software\Kui"
  DeleteRegKey HKCU "${APP}"
  DeleteRegKey HKCU "${UNINSTALL}"
  Delete "$SMPROGRAMS\Kui.lnk"
  Delete "$INSTDIR\kui-desktop.exe"
  Delete "$INSTDIR\kui.ico"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
SectionEnd
