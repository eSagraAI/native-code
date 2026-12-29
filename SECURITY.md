# Seguridad

Native Code es un proyecto en desarrollo activo. Si encuentras una
vulnerabilidad o un problema de seguridad:

1. No abras un issue público con detalles explotables.
2. Repórtalo de forma privada a través de
   [Security Advisories](https://github.com/eSagraAI/native-code/security/advisories/new)
   del repositorio (o directamente al mantenedor del repositorio).
3. Incluye una descripción, impacto, pasos para reproducirlo y, si es posible,
   una propuesta de mitigación.

## Alcance

- El repositorio no contiene credenciales, certificados ni claves de firma.
  Los flujos de firma/notarización y publicación de releases se definirán más
  adelante y nunca deben guardar secretos en el árbol de trabajo.
- La aplicación ejecuta CLIs de agentes instalados por el usuario y reutiliza
  sus sesiones; trátalos como procesos de confianza del sistema del usuario.
- Una máquina remota ejecuta agentes con el usuario con el que la añades por
  SSH, y ese usuario es la frontera de seguridad. El host escucha solo en
  loopback, exige un token revocable por equipo y no admite Bots ni Computer Use
  hasta que se le permite. Detalles en
  [docs/REMOTE_ACCESS.md](docs/REMOTE_ACCESS.md#3-seguridad).
- Los recursos de marca temporales en `assets/branding/` no son secretos.

## CI local

No hay GitHub Actions ni workflows en el repositorio: todas las comprobaciones
se ejecutan en local con `npm run check` (ver
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md)) antes de abrir o integrar un PR. Los
paquetes del host remoto se compilan en equipos propios y su SHA-256 se verifica
al preparar una release ([docs/RELEASES.md](docs/RELEASES.md)).
