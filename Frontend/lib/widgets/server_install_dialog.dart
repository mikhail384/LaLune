// SPDX-License-Identifier: Apache-2.0

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:url_launcher/url_launcher.dart';

import 'glass_dialog.dart';
import 'point_dialog.dart';

const _csqttCommand = r'''(
  set -eu
  f="$PWD/install-csqtt.sh"
  printf '%s  %s\n' '7063dc0bf813ac51a34ca112a190166857df94bc3023e44a40cd5dbfbdac701e' "$f" | sha256sum -c
  if [ "$(id -u)" -eq 0 ]; then bash "$f"; else sudo bash "$f"; fi
)''';

const _totsCommand = r'''(
  set -eu
  f=$(mktemp)
  trap 'rm -f -- "$f"' EXIT
  curl -fsSL --proto '=https' 'https://raw.githubusercontent.com/Endlad2/ToTS/07b57604b55b12fa04376f37eb1df2a05f2a3562/scripts/install-server.sh' -o "$f"
  if [ "$(id -u)" -eq 0 ]; then bash "$f"; else sudo bash "$f"; fi
)''';

enum _Protocol {
  csqtt(
    'CSQTT 2.5 / 2.1.9',
    'Ubuntu или Debian с systemd, x64 или ARM64. Скачай install-csqtt.sh '
        'из приватного репозитория, перенеси файл на VPS и запусти команду рядом с ним.',
    'mikhail384/csqtt-prerelise/blob/d63776fe34a5372064d4a2283aa1e8ffeef021f4/install-csqtt.sh',
    _csqttCommand,
  ),
  csqttr(
    'CSQTTR',
    'Открой раздел установки сервера в приложении CSQTTR и укажи SSH-доступ к VPS.',
    'Endlad2/csqttr-core',
  ),
  rovs(
    'RoVS',
    'Открой «Серверы» в приложении RoVS и укажи SSH-доступ к VPS.',
    'Endlad2/RoVS#установка-сервера-из-android',
  ),
  tots(
    'ToTS',
    'Linux x64 с systemd. После первой установки укажи адрес VPS в '
        'TOTS_PUBLIC_HOST в /etc/tots/server.env, затем запусти tots-server.service.',
    'Endlad2/ToTS',
    _totsCommand,
  ),
  wdtt(
    'WDTT / WDTToR',
    'Для сервера используй инструкции оригинального WDTT. WDTToR подключается к этому серверу.',
    'amurcanov/proxy-turn-vk-android',
  ),
  mrtt(
    'MRTT',
    'Открой раздел развёртывания сервера в приложении MRTT и укажи SSH-доступ к VPS.',
    'Endlad2/MRTT',
  ),
  mdtt(
    'MDTT',
    'Для серверной привязки TURN через MDTT используй развёртывание из приложения MRTT.',
    'Endlad2/MRTT',
  );

  const _Protocol(this.label, this.instructions, this.project, [this.command]);

  final String label;
  final String instructions;
  final String project;
  final String? command;
}

Future<void> showServerInstallDialog(BuildContext context) async {
  await showPointDialog<void>(
    context: context,
    builder: (_) => const _ServerInstallDialog(),
  );
}

class _ServerInstallDialog extends StatefulWidget {
  const _ServerInstallDialog();

  @override
  State<_ServerInstallDialog> createState() => _ServerInstallDialogState();
}

class _ServerInstallDialogState extends State<_ServerInstallDialog> {
  _Protocol _protocol = _Protocol.csqtt;
  String? _status;

  Future<void> _copyCommand() async {
    final protocol = _protocol;
    await Clipboard.setData(ClipboardData(text: protocol.command!));
    if (mounted && protocol == _protocol) {
      setState(
        () => _status = 'Команда скопирована. Вставь её в терминал VPS.',
      );
    }
  }

  Future<void> _openInstructions() async {
    final protocol = _protocol;
    final uri = Uri.parse('https://github.com/${protocol.project}');
    try {
      if (await launchUrl(uri, mode: LaunchMode.externalApplication)) return;
    } catch (_) {
      // Keep the documentation reachable without a registered browser.
    }
    await Clipboard.setData(ClipboardData(text: uri.toString()));
    if (mounted && protocol == _protocol) {
      setState(() => _status = 'Ссылка на инструкцию скопирована.');
    }
  }

  @override
  Widget build(BuildContext context) {
    final command = _protocol.command;
    return GlassAlertDialog(
      title: const Text('Установка сервера'),
      scrollable: true,
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          DropdownButtonFormField<_Protocol>(
            initialValue: _protocol,
            isExpanded: true,
            decoration: const InputDecoration(labelText: 'Протокол'),
            items: [
              for (final protocol in _Protocol.values)
                DropdownMenuItem(value: protocol, child: Text(protocol.label)),
            ],
            onChanged: (protocol) {
              if (protocol == null) return;
              setState(() {
                _protocol = protocol;
                _status = null;
              });
            },
          ),
          const SizedBox(height: 16),
          Text(_protocol.instructions),
          if (_status case final status?) ...[
            const SizedBox(height: 12),
            Text(
              status,
              style: TextStyle(color: Theme.of(context).colorScheme.primary),
            ),
          ],
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: const Text('Закрыть'),
        ),
        if (command != null)
          TextButton(
            onPressed: _openInstructions,
            child: Text(
              _protocol == _Protocol.csqtt ? 'Файл установщика' : 'Инструкция',
            ),
          ),
        FilledButton.icon(
          onPressed: command == null ? _openInstructions : _copyCommand,
          icon: Icon(command == null ? Icons.open_in_new : Icons.copy_outlined),
          label: Text(
            command == null ? 'Открыть инструкцию' : 'Скопировать команду',
          ),
        ),
      ],
    );
  }
}
