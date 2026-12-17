@echo off
rem Serves the book at http://127.0.0.1:3000 and rebuilds it, reloading the browser, on every saved change.
setlocal
set PATH=%~dp0tools;%PATH%
set MDBOOK_BUILD__CREATE_MISSING=false
cd /d %~dp0
mdbook-mermaid install . || exit /b 1
mdbook serve -n 127.0.0.1 -p 3000 %*
