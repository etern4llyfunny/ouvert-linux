"""Проверка необязательного пароля root без запуска установки."""
import os

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")

from PySide6.QtWidgets import QApplication

from config_gen import build_creds
from i18n import set_lang, tr
from pages import UserPage
from wizard import InstallerWindow


app = QApplication([])
window = InstallerWindow()
page = next(p for p in window.pages if isinstance(p, UserPage))
page.username.setText("testuser")
page.password.setText("user-secret")
page.password2.setText("user-secret")

assert window._validate_user() is None
assert "!root-password" not in build_creds(window.state)

page.root_password.setText("root-secret")
assert window._validate_user() == tr("err_root_pass")
page.root_password2.setText("root-secret")
assert window._validate_user() is None
assert build_creds(window.state)["!root-password"] == "root-secret"

page.root_password.clear()
assert window._validate_user() == tr("err_root_pass")
page.root_password2.clear()
assert window._validate_user() is None
assert "!root-password" not in build_creds(window.state)

for lang in ("ru", "en"):
    set_lang(lang)
    page.retranslate()
    assert page.l_root_pass.text() == tr("root_password")
    assert page.root_note.text() == tr("root_password_note")

print("root password: OK")
