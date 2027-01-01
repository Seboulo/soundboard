; Ajouts à l'installateur de Tauri (bundle > windows > nsis > installerHooks).
; Windows garde en mémoire l'icône d'un programme : après un changement de logo,
; les raccourcis et la barre des tâches gardent l'ancien. On lui fait tout relire.
!macro NSIS_HOOK_POSTINSTALL
  ; SHCNE_UPDATEITEM, puis SHCNE_ASSOCCHANGED
  System::Call 'shell32::SHChangeNotify(i 0x2000, i 0x1005, w "$INSTDIR\${MAINBINARYNAME}.exe", p 0)'
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
  ; L'installateur est en 32 bits : Sysnative mène au vrai System32.
  ${If} ${FileExists} "$WINDIR\Sysnative\ie4uinit.exe"
    Exec '"$WINDIR\Sysnative\ie4uinit.exe" -show'
  ${EndIf}
  ClearErrors
!macroend
