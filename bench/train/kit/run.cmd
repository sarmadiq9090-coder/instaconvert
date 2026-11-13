@echo off
rem InstaConvert local evaluation kit. Usage: run.cmd "C:\folder\with\pdfs" [out.json]
rem Writes ONE file of aggregate numbers (default: icx-eval-result.json next to this file). No text, no images.
setlocal
set "KIT=%~dp0"
if "%~1"=="--selftest" (
  "%KIT%python\python.exe" -I -X utf8 "%KIT%app\owner_eval.py" --selftest
  exit /b %errorlevel%
)
if "%~1"=="" (
  echo usage: run.cmd "C:\folder\with\pdfs" [out.json]
  exit /b 2
)
set "OUT=%~2"
if "%OUT%"=="" set "OUT=%KIT%icx-eval-result.json"
"%KIT%python\python.exe" -I -X utf8 "%KIT%app\owner_eval.py" "%~1" "%OUT%" --threads 4
endlocal
