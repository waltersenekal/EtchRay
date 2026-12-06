@echo off
rem Creates a private virtual environment, installs requirements.txt, then runs the simulator.
rem Arguments are passed through, e.g. run.bat --name "my simulator".
setlocal
set "HERE=%~dp0"
set "PY=py -3"
where py >nul 2>nul || set "PY=python"

if not exist "%HERE%.venv\Scripts\python.exe" (
    echo Creating %HERE%.venv ...
    %PY% -m venv "%HERE%.venv" || goto :error
)

call "%HERE%.venv\Scripts\activate.bat" || goto :error
python -m pip install --disable-pip-version-check --quiet -r "%HERE%requirements.txt" || goto :error
python "%HERE%ruida_sim.py" %*
exit /b %errorlevel%

:error
echo error: could not prepare the Python environment 1>&2
exit /b 1
