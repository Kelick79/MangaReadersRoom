; MangaReadersRoom installer (Inno Setup 6.3+ / 7)
;
; * Installs per user, without admin rights, to %LOCALAPPDATA%\Programs\MangaReadersRoom
;   (an "all users" install is offered only if the user asks for it).
; * Adds a Start menu entry, "Open with" entries for comic / text / image files and an
;   "Open with MangaReadersRoom" item on folders. It never takes over a file type: Windows
;   asks the user which app to use.
; * The uninstaller removes every file and registry entry it created, then asks whether to
;   delete the reading data (%APPDATA%\MangaReadersRoom: library, positions, settings).
;
; Build: ISCC /DAppVersion=0.2.1 packaging\installer\MangaReadersRoom.iss

#define AppName "MangaReadersRoom"
; What people see. AppName stays the internal name: install folder, data folder,
; registry keys and ProgIDs, so upgrades keep finding existing installs and data.
#define AppTitle "Manga Readers Room"
#define AppExe "MangaReadersRoom.exe"
#ifndef AppVersion
  #define AppVersion "0.2.1"
#endif
#define Lang(Name) FileExists(AddBackslash(CompilerPath) + "Languages\" + Name + ".isl")

[Setup]
AppId={{8F3C2A51-6B2E-4C1D-9A7E-3D5B1F0C9E42}
AppName={#AppTitle}
AppVersion={#AppVersion}
AppVerName={#AppTitle} {#AppVersion}
AppPublisher=Kelick - Directed by Human
AppCopyright=© 2026 Kelick - Directed by Human
VersionInfoCompany=Kelick - Directed by Human
VersionInfoCopyright=© 2026 Kelick - Directed by Human
VersionInfoProductName={#AppTitle}
VersionInfoVersion={#AppVersion}
AppPublisherURL=https://github.com/Kelick79/MangaReadersRoom
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesAssociations=yes
CloseApplications=yes
WizardStyle=modern
SetupIconFile=..\icons\app.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppTitle}
OutputDir=..\..\dist
OutputBaseFilename={#AppName}-{#AppVersion}-setup-x64
Compression=lzma2/max
SolidCompression=yes
ShowLanguageDialog=auto

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if Lang("Korean")
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
#endif
#if Lang("Japanese")
Name: "ja"; MessagesFile: "compiler:Languages\Japanese.isl"
#endif
#if Lang("ChineseSimplified")
Name: "zhHans"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif
#if Lang("ChineseTraditional")
Name: "zhHant"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"
#endif
#if Lang("Spanish")
Name: "es"; MessagesFile: "compiler:Languages\Spanish.isl"
#endif
#if Lang("BrazilianPortuguese")
Name: "ptBR"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
#endif
#if Lang("French")
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
#endif
#if Lang("German")
Name: "de"; MessagesFile: "compiler:Languages\German.isl"
#endif
#if Lang("Russian")
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"
#endif

[CustomMessages]
en.OpenFolder=Open with Manga Readers Room
en.FolderTask=Add "Open with Manga Readers Room" to folders
en.DeleteData=Also delete your library, reading positions and settings?%n%n(%1)
en.ComicFile=Comic book archive
en.TextFile=Text novel
#if Lang("Korean")
ko.OpenFolder=Manga Readers Room으로 열기
ko.FolderTask=폴더 메뉴에 "Manga Readers Room으로 열기" 추가
ko.DeleteData=서재 목록, 읽던 위치, 설정도 함께 지울까요?%n%n(%1)
ko.ComicFile=만화 압축 파일
ko.TextFile=텍스트 소설
#endif
#if Lang("Japanese")
ja.OpenFolder=Manga Readers Room で開く
ja.FolderTask=フォルダーのメニューに「Manga Readers Room で開く」を追加
ja.DeleteData=ライブラリ、読書位置、設定も削除しますか?%n%n(%1)
ja.ComicFile=コミック アーカイブ
ja.TextFile=テキスト小説
#endif
#if Lang("ChineseSimplified")
zhHans.OpenFolder=用 Manga Readers Room 打开
zhHans.FolderTask=在文件夹菜单中添加“用 Manga Readers Room 打开”
zhHans.DeleteData=同时删除书库、阅读位置和设置吗?%n%n(%1)
zhHans.ComicFile=漫画压缩包
zhHans.TextFile=文本小说
#endif
#if Lang("ChineseTraditional")
zhHant.OpenFolder=用 Manga Readers Room 開啟
zhHant.FolderTask=在資料夾選單中加入「用 Manga Readers Room 開啟」
zhHant.DeleteData=同時刪除書庫、閱讀位置和設定嗎?%n%n(%1)
zhHant.ComicFile=漫畫壓縮檔
zhHant.TextFile=文字小說
#endif
#if Lang("Spanish")
es.OpenFolder=Abrir con Manga Readers Room
es.FolderTask=Añadir "Abrir con Manga Readers Room" a las carpetas
es.DeleteData=¿Borrar también tu biblioteca, posiciones de lectura y ajustes?%n%n(%1)
es.ComicFile=Archivo de cómic
es.TextFile=Novela de texto
#endif
#if Lang("BrazilianPortuguese")
ptBR.OpenFolder=Abrir com Manga Readers Room
ptBR.FolderTask=Adicionar "Abrir com Manga Readers Room" às pastas
ptBR.DeleteData=Apagar também sua biblioteca, posições de leitura e configurações?%n%n(%1)
ptBR.ComicFile=Arquivo de quadrinhos
ptBR.TextFile=Romance em texto
#endif
#if Lang("French")
fr.OpenFolder=Ouvrir avec Manga Readers Room
fr.FolderTask=Ajouter « Ouvrir avec Manga Readers Room » aux dossiers
fr.DeleteData=Supprimer aussi votre bibliothèque, vos positions de lecture et vos réglages ?%n%n(%1)
fr.ComicFile=Archive de bande dessinée
fr.TextFile=Roman texte
#endif
#if Lang("German")
de.OpenFolder=Mit Manga Readers Room öffnen
de.FolderTask=„Mit Manga Readers Room öffnen“ zu Ordnern hinzufügen
de.DeleteData=Auch Bibliothek, Lesepositionen und Einstellungen löschen?%n%n(%1)
de.ComicFile=Comic-Archiv
de.TextFile=Textroman
#endif
#if Lang("Russian")
ru.OpenFolder=Открыть в Manga Readers Room
ru.FolderTask=Добавить «Открыть в Manga Readers Room» в меню папок
ru.DeleteData=Удалить также библиотеку, позиции чтения и настройки?%n%n(%1)
ru.ComicFile=Архив комикса
ru.TextFile=Текстовый роман
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "folder"; Description: "{cm:FolderTask}"

[Files]
Source: "..\..\target\release\mrr.exe"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\icons\comic.ico"; DestDir: "{app}\icons"; Flags: ignoreversion
Source: "..\icons\text.ico"; DestDir: "{app}\icons"; Flags: ignoreversion
; pdfium renders PDF pages that are not plain embedded pictures (fetched by CI, see
; packaging/fetch-pdfium.ps1). Loaded only when such a page is opened.
Source: "..\..\target\release\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\pdfium-licenses.txt"; DestDir: "{app}"; Flags: ignoreversion
; the library's line icons are drawn from Lucide (ISC licence)
Source: "..\icons\Lucide-LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
; RIDIBatang, the default serif for novels (OFL 1.1; fetched by CI, see packaging/fetch-font.ps1)
Source: "..\..\target\release\fonts\*"; DestDir: "{app}\fonts"; Flags: ignoreversion skipifsourcedoesntexist

[InstallDelete]
; shortcuts from versions before 0.2.4, named without spaces
Type: files; Name: "{autoprograms}\MangaReadersRoom.lnk"
Type: files; Name: "{autodesktop}\MangaReadersRoom.lnk"

[Icons]
Name: "{autoprograms}\{#AppTitle}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppTitle}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; HKA = HKCU for a per-user install, HKLM for an all-users install.
; --- ProgIDs (icons + open command) ---
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Comic"; ValueType: string; ValueData: "{cm:ComicFile}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Comic\DefaultIcon"; ValueType: string; ValueData: "{app}\icons\comic.ico"
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Comic\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Text"; ValueType: string; ValueData: "{cm:TextFile}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Text\DefaultIcon"; ValueType: string; ValueData: "{app}\icons\text.ico"
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Text\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Image"; ValueType: string; ValueData: "{#AppTitle}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Image\DefaultIcon"; ValueType: string; ValueData: "{app}\{#AppExe},0"
Root: HKA; Subkey: "Software\Classes\MangaReadersRoom.Image\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
; --- "Open with" lists (never the default; Windows lets the user choose) ---
Root: HKA; Subkey: "Software\Classes\.cbz\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.zip\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.cbr\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.rar\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.cb7\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.7z\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.epub\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Comic"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.txt\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Text"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.jpg\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.jpeg\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.png\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.webp\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.gif\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.bmp\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.avif\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\.jxl\OpenWithProgids"; ValueType: string; ValueName: "MangaReadersRoom.Image"; ValueData: ""; Flags: uninsdeletevalue
; --- Application registration (shows up in "Open with" and Default apps settings) ---
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppTitle}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKA; Subkey: "Software\{#AppName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\{#AppName}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#AppTitle}"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Manga, comic and novel reader"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".cbz"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".zip"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".cbr"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".rar"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".cb7"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".7z"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".epub"; ValueData: "MangaReadersRoom.Comic"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".txt"; ValueData: "MangaReadersRoom.Text"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".jpg"; ValueData: "MangaReadersRoom.Image"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".png"; ValueData: "MangaReadersRoom.Image"
Root: HKA; Subkey: "Software\{#AppName}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".webp"; ValueData: "MangaReadersRoom.Image"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#AppName}"; ValueData: "Software\{#AppName}\Capabilities"; Flags: uninsdeletevalue
; --- Folder context menu ---
Root: HKA; Subkey: "Software\Classes\Directory\shell\{#AppName}"; ValueType: string; ValueData: "{cm:OpenFolder}"; Flags: uninsdeletekey; Tasks: folder
Root: HKA; Subkey: "Software\Classes\Directory\shell\{#AppName}"; ValueType: string; ValueName: "Icon"; ValueData: "{app}\{#AppExe},0"; Tasks: folder
Root: HKA; Subkey: "Software\Classes\Directory\shell\{#AppName}\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: folder

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppTitle}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{userappdata}\{#AppName}');
    if DirExists(DataDir) and (not UninstallSilent) then
      if MsgBox(FmtMessage(CustomMessage('DeleteData'), [DataDir]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
        DelTree(DataDir, True, True, True);
  end;
end;
