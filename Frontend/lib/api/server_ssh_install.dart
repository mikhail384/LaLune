// SPDX-License-Identifier: Apache-2.0

import 'dart:convert';
import 'dart:io';
import 'dart:math';
import 'dart:typed_data';

import 'package:dartssh2/dartssh2.dart';

enum SshServerProtocol { rovs, tots }

typedef ServerInstallResult =
    ({String? panel, String? password, String? tunnelPassword});

Future<ServerInstallResult> installServerOverSsh({
  required SshServerProtocol protocol,
  required String host,
  required int port,
  required String username,
  required String password,
  required String? privateKey,
  required String? passphrase,
  required String sudoPassword,
  required Future<bool> Function(String algorithm, String fingerprint)
  verifyHost,
  required void Function(String) onProgress,
}) async {
  if (InternetAddress.tryParse(host)?.type != InternetAddressType.IPv4 ||
      port < 1 ||
      port > 65535 ||
      sudoPassword.contains(RegExp(r'[\r\n]'))) {
    throw ArgumentError('Некорректные параметры SSH.');
  }
  final keys =
      privateKey == null ? null : SSHKeyPair.fromPem(privateKey, passphrase);
  onProgress('Подключение по SSH…');
  final socket = await SSHSocket.connect(
    host,
    port,
    timeout: const Duration(seconds: 12),
  );
  final client = SSHClient(
    socket,
    username: username,
    identities: keys,
    onPasswordRequest: keys == null ? () => password : null,
    onVerifyHostKey:
        (algorithm, bytes) => verifyHost(
          algorithm,
          'SHA256:${base64.encode(bytes).replaceAll('=', '')}',
        ),
    authTimeout: const Duration(minutes: 2),
  );
  try {
    await client.authenticated.timeout(const Duration(minutes: 2));
    final identity = await client
        .runWithResult('id -u')
        .timeout(const Duration(seconds: 15));
    final uid = utf8.decode(identity.output).trim();
    if (identity.exitCode != 0 || int.tryParse(uid) == null) {
      throw StateError('Не удалось определить права пользователя SSH.');
    }
    final panelPassword = _randomPassword();
    final tunnelPassword = _randomPassword();
    final command =
        uid == '0'
            ? 'bash -s'
            : sudoPassword.isEmpty
            ? 'sudo -n bash -s'
            : "sudo -S -p '' bash -s";
    final script = switch (protocol) {
      SshServerProtocol.rovs => _rovs(
        host,
        port,
        panelPassword,
        tunnelPassword,
      ),
      SshServerProtocol.tots => _tots(host),
    };
    final session = await client
        .execute(command)
        .timeout(const Duration(seconds: 15));
    final tail = <String>[];
    void receive(String line) {
      final clean =
          line
              .replaceAll(RegExp(r'\x1b\[[0-?]*[ -/]*[@-~]'), '')
              .replaceAll(panelPassword, '•••')
              .replaceAll(tunnelPassword, '•••')
              .trim();
      if (clean.isEmpty) return;
      tail.add(clean.length > 240 ? clean.substring(0, 240) : clean);
      if (tail.length > 4) tail.removeAt(0);
      onProgress(tail.last);
    }

    final output = Future.wait([
      utf8.decoder
          .bind(session.stdout)
          .transform(const LineSplitter())
          .forEach(receive),
      utf8.decoder
          .bind(session.stderr)
          .transform(const LineSplitter())
          .forEach(receive),
      session.done,
    ], eagerError: true).timeout(const Duration(minutes: 20));
    final input =
        uid != '0' && sudoPassword.isNotEmpty
            ? '$sudoPassword\n$script'
            : script;
    session.write(Uint8List.fromList(utf8.encode(input)));
    try {
      await Future.wait([session.stdin.close(), output], eagerError: true);
    } finally {
      session.close();
    }
    if (session.exitCode != 0) {
      throw StateError(
        tail.isEmpty ? 'Установщик завершился с ошибкой SSH.' : tail.join('\n'),
      );
    }
    return (
      panel: protocol == SshServerProtocol.rovs ? 'https://$host:46002' : null,
      password: protocol == SshServerProtocol.rovs ? panelPassword : null,
      tunnelPassword:
          protocol == SshServerProtocol.rovs ? tunnelPassword : null,
    );
  } finally {
    client.close();
  }
}

String _randomPassword() {
  final random = Random.secure();
  return base64Url.encode(List.generate(24, (_) => random.nextInt(256)));
}

String _rovs(String host, int port, String panel, String tunnel) =>
    _wrap('''export ROVS_SSH_PORT=$port ROVS_PUBLIC_IP=$host
export ROVS_RELEASE_TAG=2026.12.11.16.18.31
${r'''
if [ -e /etc/rovs ] || [ -e /usr/local/bin/rovs ] || systemctl cat rovs.service >/dev/null 2>&1; then
  echo 'RoVS уже установлен. Выберите новый VPS для первой установки.' >&2
  exit 1
fi
'''}
${_download('https://raw.githubusercontent.com/Endlad2/RoVS/986359de826a7164ffc826657c4eadbd7f59ba36/app/src/main/assets/deploy.sh', '4b85577e6c9e6a2c9e698f48c78cc7bd6517dd4158df98b0234e56f11c28aade')}
${r'''
export LALUNE_ROVS_WORK="$work"
sed -i 's|/tmp/\.rovs-upload-|\$LALUNE_ROVS_WORK/rovs-upload-|g' "$work/install.sh"
'''}
printf '%s\\n' 'ROVS_WEB_USER=admin' 'ROVS_WEB_PASS=$panel' 'ROVS_PUBLIC_IP=$host' > "\$work/rovs-upload-web.env"
printf '%s\\n' '{"main_password":"$tunnel"}' > "\$work/rovs-upload-overrides.json"
bash "\$work/install.sh" install
systemctl is-active --quiet rovs.service
''');

String _tots(String host) => _wrap('''
${r'''
if [ "$(uname -m)" != x86_64 ]; then
  echo 'Для этой установки ToTS нужен Linux x64.' >&2
  exit 1
fi
if [ -e /etc/tots/server.env ] || systemctl cat tots-server.service >/dev/null 2>&1; then
  echo 'ToTS уже установлен. Выберите новый VPS для первой установки.' >&2
  exit 1
fi
'''}
${_download('https://raw.githubusercontent.com/Endlad2/ToTS/07b57604b55b12fa04376f37eb1df2a05f2a3562/scripts/install-server.sh', _totsDigest)}
bash "\$work/install.sh"
sed -i 's/^TOTS_PUBLIC_HOST=.*/TOTS_PUBLIC_HOST=$host/' /etc/tots/server.env
grep -Fxq 'TOTS_PUBLIC_HOST=$host' /etc/tots/server.env
systemctl restart tots-server.service
systemctl is-active --quiet tots-server.service
''');

String _download(String url, String digest) => '''
curl -fsSL --proto '=https' --proto-redir '=https' --connect-timeout 15 --max-time 180 '$url' -o "\$work/install.sh"
printf '%s  %s\\n' '$digest' "\$work/install.sh" | sha256sum -c
''';

String _wrap(String body) => '''
${r'''
main() {
set -eu
umask 077
command -v systemctl >/dev/null
work="$(mktemp -d)"
trap 'rm -f -- "$work/install.sh" "$work/rovs-upload-server" "$work/rovs-upload-web.env" "$work/rovs-upload-overrides.json"; rmdir -- "$work" 2>/dev/null || true' EXIT
'''}
$body
}
main </dev/null
''';

const _totsDigest =
    'ae613dccf06eab7ad4be73da5ede1c78325466091bc0f81b343f321e64d83703';
