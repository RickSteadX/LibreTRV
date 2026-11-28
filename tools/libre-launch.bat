@echo off
rem libre-launch.bat: starts TRV against a LibreTRV server with the game's own login window: no
rem Glyph, no ticket file, no hosts edit and no administrator rights (docs/runbooks/players.md).
rem
rem   libre-launch.bat [--dry-run]
rem
rem It reads libre-server.cfg beside it (AUTH_URL, AS_ADDRESS) and, when server.pem is there, has
rem the client run the server's key exchange with it. It finds Trove_x64.exe in %TROVE_DIR%, in
rem the folder it remembered, in Glyph's default folder or in Steam's libraries, and asks once when
rem it finds none. --dry-run prints the command line and starts nothing.
setlocal EnableExtensions EnableDelayedExpansion

set "HERE=%~dp0"
if not exist "%HERE%libre-server.cfg" (
  echo libre-launch: libre-server.cfg is missing beside this script; ask your server's admin for the kit
  exit /b 1
)
set "AUTH_URL="
set "AS_ADDRESS="
for /f "usebackq eol=# tokens=1,* delims==" %%A in ("%HERE%libre-server.cfg") do (
  if /i "%%A"=="AUTH_URL" set "AUTH_URL=%%B"
  if /i "%%A"=="AS_ADDRESS" set "AS_ADDRESS=%%B"
)
if not defined AUTH_URL (echo libre-launch: AUTH_URL is missing in libre-server.cfg & exit /b 1)
if not defined AS_ADDRESS (echo libre-launch: AS_ADDRESS is missing in libre-server.cfg & exit /b 1)

set "REMEMBERED=%APPDATA%\LibreTRV\trove-dir.txt"
set "TROVE="
if defined TROVE_DIR if exist "%TROVE_DIR%\Trove_x64.exe" set "TROVE=%TROVE_DIR%"
if not defined TROVE if exist "%REMEMBERED%" (
  set /p TROVE=<"%REMEMBERED%"
  if not exist "!TROVE!\Trove_x64.exe" set "TROVE="
)
if not defined TROVE if exist "%ProgramFiles(x86)%\Glyph\Games\Trove\Live\Trove_x64.exe" set "TROVE=%ProgramFiles(x86)%\Glyph\Games\Trove\Live"
if not defined TROVE (
  set "STEAM="
  for /f "tokens=2,*" %%A in ('reg query "HKCU\Software\Valve\Steam" /v SteamPath 2^>nul ^| find "SteamPath"') do set "STEAM=%%B"
  if defined STEAM (
    set "STEAM=!STEAM:/=\!"
    call :library "!STEAM!"
    if exist "!STEAM!\steamapps\libraryfolders.vdf" (
      for /f "usebackq tokens=1,*" %%A in ("!STEAM!\steamapps\libraryfolders.vdf") do (
        if /i %%A=="path" (
          set "LIB=%%~B"
          set "LIB=!LIB:\\=\!"
          call :library "!LIB!"
        )
      )
    )
  )
)
if not defined TROVE (
  if /i "%~1"=="--dry-run" (echo libre-launch: Trove_x64.exe not found; set TROVE_DIR & exit /b 1)
  set /p "TROVE=Folder that holds Trove_x64.exe (Games\Trove\Live): "
  if not exist "!TROVE!\Trove_x64.exe" (echo libre-launch: no Trove_x64.exe there & exit /b 1)
  if not exist "%APPDATA%\LibreTRV" mkdir "%APPDATA%\LibreTRV"
  > "%REMEMBERED%" echo !TROVE!
)

set ARGS=-C "[Auth] ServerAddress = %AUTH_URL%" -C "[Auth] ChannelId = 131" -C "[AuthServer] Address = %AS_ADDRESS%"
if exist "%HERE%server.pem" set ARGS=!ARGS! -C "[KeyExchange] PublicKeyFile = %HERE%server.pem"

if /i "%~1"=="--dry-run" (
  echo cd /d "!TROVE!"
  echo "!TROVE!\Trove_x64.exe" !ARGS!
  exit /b 0
)
cd /d "!TROVE!"
start "" "!TROVE!\Trove_x64.exe" !ARGS!
exit /b 0

:library
if defined TROVE exit /b 0
if exist "%~1\steamapps\common\Trove\Games\Trove\Live\Trove_x64.exe" set "TROVE=%~1\steamapps\common\Trove\Games\Trove\Live"
exit /b 0
