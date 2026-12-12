# При удалении программы убираем её из автозагрузки; при обновлении запись остаётся.
!macro customUnInstall
  ${ifNot} ${isUpdated}
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "app.vibegram.desktop"
  ${endIf}
!macroend
