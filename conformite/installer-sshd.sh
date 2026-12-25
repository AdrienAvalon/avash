#!/bin/sh
# Installe le serveur SSH de la distribution de l'image, et le compte « essai »
# qui n'entre que par clé. Joué par Containerfile.sshd, une fois par base :
# chaque image porte donc le serveur, le shell et les outils de sa distribution.
set -eu
serveur="$1"
if command -v apt-get >/dev/null; then
  export DEBIAN_FRONTEND=noninteractive
  apt-get update
  apt-get install -y --no-install-recommends openssh-server openssh-client openssh-sftp-server
  rm -rf /var/lib/apt/lists/*
  useradd -m -s /bin/bash essai
elif command -v dnf >/dev/null; then
  dnf install -y --setopt=install_weak_deps=False openssh-server /usr/bin/ssh /usr/bin/scp findutils
  dnf clean all
  useradd -m -s /bin/bash essai
elif [ "$serveur" = dropbear ]; then
  # Dropbear n'a pas de serveur SFTP : il lance celui d'OpenSSH, comme le font
  # les routeurs et les images embarquées.
  apk add --no-cache dropbear dropbear-dbclient dropbear-scp dropbear-ssh openssh-sftp-server
  adduser -D -s /bin/sh essai
else
  apk add --no-cache openssh
  adduser -D -s /bin/sh essai
fi
# Un compte sans mot de passe est verrouillé pour OpenSSH sans PAM (Alpine).
sed -i 's/^essai:!*:/essai:*:/' /etc/shadow
mkdir -p /etc/dropbear /home/essai/.ssh
chown essai: /home/essai/.ssh
chmod 700 /home/essai/.ssh
rm -f /etc/ssh/ssh_host_*
