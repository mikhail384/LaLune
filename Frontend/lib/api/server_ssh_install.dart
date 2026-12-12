// SPDX-License-Identifier: Apache-2.0

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:dartssh2/dartssh2.dart';
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';

enum SshServerProtocol {
  rovs('RoVS'),
  tots('ToTS'),
  panel('LaLune Panel');

  const SshServerProtocol(this.label);
  final String label;
}

typedef ServerInstallResult =
    ({
      String? panel,
      String? panelUser,
      String? password,
      String? tunnelPassword,
      bool updated,
    });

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
  required void Function(String, int?) onProgress,
}) async {
  if (InternetAddress.tryParse(host)?.type != InternetAddressType.IPv4 ||
      port < 1 ||
      port > 65535 ||
      sudoPassword.contains(RegExp(r'[\r\n]'))) {
    throw ArgumentError('Некорректные параметры SSH.');
  }
  final keys =
      privateKey == null ? null : SSHKeyPair.fromPem(privateKey, passphrase);
  onProgress('Подключение по SSH…', 3);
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
    final asset = (await rootBundle.loadString(
      'updater/${protocol.name}-server.sh',
    )).replaceAll('\r\n', '\n');
    final script = '''
main() {
export ROVS_SSH_PORT=$port ROVS_PUBLIC_IP=$host LALUNE_HOST=$host
export LALUNE_PANEL_PASSWORD=$panelPassword LALUNE_TUNNEL_PASSWORD=$tunnelPassword
$asset
}
main </dev/null
''';
    final session = await client
        .execute(command)
        .timeout(const Duration(seconds: 15));
    final tail = <String>[];
    int? panelPort;
    String? panelUser;
    String? actualPanelPassword;
    String? panelPath;
    var updated = false;
    var confirmed = false;
    void receive(String line) {
      final parts = line.trim().split('|');
      if (parts.first == 'LALUNE_PANEL') {
        if (parts.length == 4) {
          String? decode(String value) {
            try {
              return value.isEmpty ? null : utf8.decode(base64.decode(value));
            } on FormatException {
              return null;
            }
          }

          panelUser = decode(parts[1]);
          actualPanelPassword = decode(parts[2]);
          panelPath = decode(parts[3]);
        }
        return;
      }
      if (parts.length == 3 && parts.first == 'LALUNE_RESULT') {
        updated = parts[1] == 'update';
        panelPort = int.tryParse(parts[2]);
        confirmed = true;
        return;
      }
      final clean =
          line
              .replaceAll(RegExp(r'\x1b\[[0-?]*[ -/]*[@-~]'), '')
              .replaceAll(panelPassword, '•••')
              .replaceAll(tunnelPassword, '•••')
              .trim();
      if (clean.isEmpty) return;
      tail.add(clean.length > 240 ? clean.substring(0, 240) : clean);
      if (tail.length > 4) tail.removeAt(0);
      if (parts.length >= 3 &&
          (parts.first == 'LALUNE_PROGRESS' ||
              parts.first == 'ROVS_PROGRESS')) {
        final value = double.tryParse(parts[1]);
        if (value != null && value.isFinite) {
          final percent = parts.first == 'ROVS_PROGRESS' ? value * 100 : value;
          onProgress(parts.skip(2).join('|'), percent.round().clamp(0, 99));
          return;
        }
      }
      onProgress(tail.last, null);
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
    if (session.exitCode != 0 || !confirmed) {
      throw StateError(
        tail.isEmpty ? 'Установщик завершился с ошибкой SSH.' : tail.join('\n'),
      );
    }
    return (
      panel:
          panelPort == null || protocol == SshServerProtocol.panel
              ? null
              : Uri(
                scheme: 'https',
                host: host,
                port: panelPort,
                path:
                    panelPath == null
                        ? ''
                        : '/${panelPath!.replaceFirst(RegExp(r'^/+'), '')}',
              ).toString(),
      panelUser:
          panelUser ??
          (protocol == SshServerProtocol.rovs && !updated ? 'admin' : null),
      password:
          actualPanelPassword ??
          (protocol == SshServerProtocol.rovs && !updated
              ? panelPassword
              : null),
      tunnelPassword:
          protocol == SshServerProtocol.rovs && !updated
              ? tunnelPassword
              : null,
      updated: updated,
    );
  } finally {
    client.close();
  }
}

String _randomPassword() {
  final random = Random.secure();
  return base64Url.encode(List.generate(24, (_) => random.nextInt(256)));
}

SSHClient? _panelClient;
Timer? _panelTimer;

Future<void> openPanelOverSsh(Map<String, dynamic> server) async {
  final access = server['sshAccess'] as Map<String, dynamic>?;
  final fingerprint = access?['fingerprint'] as String?;
  if (access == null || fingerprint == null) {
    throw StateError('Сначала сохрани SSH-доступ к этому VPS.');
  }
  final key = access['privateKey'] as String?;
  final identities =
      key == null
          ? null
          : SSHKeyPair.fromPem(key, access['passphrase'] as String?);
  final client = SSHClient(
    await SSHSocket.connect(
      server['host'] as String,
      server['port'] as int,
      timeout: const Duration(seconds: 12),
    ),
    username: server['sshUser'] as String,
    identities: identities,
    onPasswordRequest:
        identities == null ? () => access['password'] as String? : null,
    onVerifyHostKey:
        (_, bytes) =>
            fingerprint == 'SHA256:${base64.encode(bytes).replaceAll('=', '')}',
    authTimeout: const Duration(seconds: 20),
  );
  try {
    await client.authenticated.timeout(const Duration(seconds: 20));
    final probe = await client
        .forwardLocal('127.0.0.1', 8080)
        .timeout(const Duration(seconds: 10));
    probe.close();
    final listener = await ServerSocket.bind(InternetAddress.loopbackIPv4, 0);
    final sockets = <Socket>{};
    listener.listen((socket) async {
      sockets.add(socket);
      SSHForwardChannel? channel;
      try {
        channel = await client.forwardLocal('127.0.0.1', 8080);
        await Future.any([
          socket.cast<List<int>>().pipe(channel.sink),
          channel.stream.cast<List<int>>().pipe(socket),
        ]);
      } catch (_) {
        // Closing the local socket lets the browser retry the request.
      } finally {
        channel?.close();
        sockets.remove(socket);
        socket.destroy();
      }
    });
    unawaited(
      client.done.then<void>((_) {}, onError: (Object _) {}).whenComplete(
        () async {
          for (final socket in sockets) {
            socket.destroy();
          }
          await listener.close();
        },
      ),
    );
    final uri = Uri(scheme: 'http', host: '127.0.0.1', port: listener.port);
    if (!await launchUrl(uri, mode: LaunchMode.externalApplication)) {
      throw StateError('Не удалось открыть браузер.');
    }
    _panelTimer?.cancel();
    _panelClient?.close();
    _panelClient = client;
    _panelTimer = Timer(const Duration(hours: 1), client.close);
  } catch (_) {
    client.close();
    rethrow;
  }
}
