// SPDX-License-Identifier: Apache-2.0

import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';

import '../api/server_ssh_install.dart';
import '../state/server_install_job.dart';
import 'glass_dialog.dart';
import 'point_dialog.dart';

Future<void> showServerSshDialog(
  BuildContext context,
  SshServerProtocol protocol, {
  String host = '',
  int port = 22,
  String login = 'root',
}) async {
  await showPointDialog<void>(
    context: context,
    barrierDismissible: false,
    builder:
        (_) => _ServerSshDialog(
          protocol: protocol,
          host: host,
          port: port,
          login: login,
        ),
  );
}

class _ServerSshDialog extends ConsumerStatefulWidget {
  const _ServerSshDialog({
    required this.protocol,
    required this.host,
    required this.port,
    required this.login,
  });

  final SshServerProtocol protocol;
  final String host;
  final int port;
  final String login;

  @override
  ConsumerState<_ServerSshDialog> createState() => _ServerSshDialogState();
}

class _ServerSshDialogState extends ConsumerState<_ServerSshDialog> {
  final _form = GlobalKey<FormState>();
  late final _host = TextEditingController(text: widget.host);
  late final _port = TextEditingController(text: '${widget.port}');
  late final _login = TextEditingController(text: widget.login);
  final _password = TextEditingController();
  final _passphrase = TextEditingController();
  final _sudo = TextEditingController();
  String? _key;
  String? _keyName;
  bool _useKey = false;
  bool _busy = false;
  bool _verified = false;
  String? _error;
  ServerInstallResult? _result;

  @override
  void dispose() {
    for (final controller in [
      _host,
      _port,
      _login,
      _password,
      _passphrase,
      _sudo,
    ]) {
      controller.dispose();
    }
    _key = null;
    super.dispose();
  }

  Future<void> _pickKey() async {
    try {
      final picked = await FilePicker.platform.pickFiles(withData: false);
      if (picked == null || !mounted || _busy) return;
      final file = picked.files.single;
      if (file.size > 65536) throw const FormatException();
      final path = file.path;
      final bytes = path == null ? file.bytes : await File(path).readAsBytes();
      if (bytes == null || bytes.length > 65536) throw const FormatException();
      final key = utf8.decode(bytes);
      if (!key.contains('PRIVATE KEY-----')) throw const FormatException();
      if (mounted && !_busy) {
        setState(() {
          _key = key;
          _keyName = file.name;
          _error = null;
        });
      }
    } catch (_) {
      if (mounted) {
        setState(() => _error = 'Не удалось прочитать приватный SSH-ключ.');
      }
    }
  }

  Future<bool> _verifyHost(String algorithm, String fingerprint) async {
    if (!mounted) return false;
    final accepted =
        await showPointDialog<bool>(
          context: context,
          builder:
              (context) => GlassAlertDialog(
                title: const Text('Ключ сервера SSH'),
                content: SelectableText(
                  '${_host.text.trim()}:${_port.text.trim()}\n$algorithm\n$fingerprint\n\n'
                  'Сверь отпечаток с ключом своего VPS перед подключением.',
                ),
                actions: [
                  TextButton(
                    onPressed: () => Navigator.pop(context, false),
                    child: const Text('Отмена'),
                  ),
                  FilledButton(
                    onPressed: () => Navigator.pop(context, true),
                    child: const Text('Отпечаток совпадает'),
                  ),
                ],
              ),
        ) ??
        false;
    if (mounted && accepted) setState(() => _verified = true);
    return accepted;
  }

  Future<void> _install() async {
    if (_busy || !_form.currentState!.validate()) return;
    if (_useKey && _key == null) {
      setState(() => _error = 'Выбери файл приватного SSH-ключа.');
      return;
    }
    setState(() {
      _busy = true;
      _verified = false;
      _error = null;
    });
    try {
      final job = ref.read(serverInstallJobProvider.notifier);
      final result = await job.run(
        (progress) => installServerOverSsh(
          protocol: widget.protocol,
          host: _host.text.trim(),
          port: int.parse(_port.text.trim()),
          username: _login.text.trim(),
          password: _password.text,
          privateKey: _useKey ? _key : null,
          passphrase: _passphrase.text.isEmpty ? null : _passphrase.text,
          sudoPassword: _sudo.text,
          verifyHost: _verifyHost,
          onProgress: progress,
        ),
        server: (
          protocol: widget.protocol,
          host: _host.text.trim(),
          port: int.parse(_port.text.trim()),
          sshUser: _login.text.trim(),
        ),
      );
      if (mounted && result != null) {
        _password.clear();
        _passphrase.clear();
        _sudo.clear();
        setState(() {
          _key = null;
          _result = result;
        });
      } else if (mounted) {
        setState(() => _error = ref.read(serverInstallJobProvider).error);
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Widget _field(
    String label,
    TextEditingController controller, {
    bool secret = false,
    String? Function(String?)? validate,
    TextInputType? keyboard,
  }) => Padding(
    padding: const EdgeInsets.only(bottom: 12),
    child: TextFormField(
      controller: controller,
      enabled: !_busy,
      obscureText: secret,
      enableSuggestions: !secret,
      autocorrect: false,
      keyboardType: keyboard,
      decoration: InputDecoration(labelText: label),
      validator: validate,
    ),
  );

  @override
  Widget build(BuildContext context) {
    final result = _result;
    final job = ref.watch(serverInstallJobProvider);
    return PopScope(
      canPop: !_busy || _verified,
      child: GlassAlertDialog(
        scrollable: true,
        title: Text(
          widget.protocol == SshServerProtocol.rovs
              ? 'Установка RoVS'
              : 'Установка ToTS',
        ),
        content:
            result != null
                ? ServerInstallResultDetails(result: result)
                : Form(
                  key: _form,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      _field(
                        'IPv4 VPS',
                        _host,
                        keyboard: TextInputType.url,
                        validate:
                            (value) =>
                                InternetAddress.tryParse(
                                          value?.trim() ?? '',
                                        )?.type ==
                                        InternetAddressType.IPv4
                                    ? null
                                    : 'Укажи IPv4 сервера',
                      ),
                      _field(
                        'Порт SSH',
                        _port,
                        keyboard: TextInputType.number,
                        validate: (value) {
                          final port = int.tryParse(value?.trim() ?? '');
                          return port != null && port >= 1 && port <= 65535
                              ? null
                              : 'Порт от 1 до 65535';
                        },
                      ),
                      _field(
                        'Логин SSH',
                        _login,
                        validate:
                            (text) =>
                                RegExp(
                                      r'^[A-Za-z0-9_.-]+$',
                                    ).hasMatch(text?.trim() ?? '')
                                    ? null
                                    : 'Укажи логин',
                      ),
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        title: const Text('Войти по SSH-ключу'),
                        value: _useKey,
                        onChanged:
                            _busy
                                ? null
                                : (value) => setState(() => _useKey = value),
                      ),
                      if (_useKey) ...[
                        OutlinedButton.icon(
                          onPressed: _busy ? null : _pickKey,
                          icon: const Icon(Icons.key),
                          label: Text(_keyName ?? 'Выбрать приватный ключ'),
                        ),
                        _field(
                          'Пароль ключа (если задан)',
                          _passphrase,
                          secret: true,
                        ),
                      ] else
                        _field(
                          'Пароль SSH',
                          _password,
                          secret: true,
                          validate:
                              (text) =>
                                  text?.isNotEmpty == true
                                      ? null
                                      : 'Укажи пароль SSH',
                        ),
                      _field(
                        'Пароль sudo (если требуется)',
                        _sudo,
                        secret: true,
                        validate:
                            (text) =>
                                RegExp(r'[\r\n]').hasMatch(text ?? '')
                                    ? 'Пароль должен быть в одной строке'
                                    : null,
                      ),
                      if (_busy) ...[
                        LinearProgressIndicator(value: job.percent / 100),
                        Text('${job.percent}% · ${job.status}'),
                      ],
                      if (_error case final error?)
                        Text(
                          error,
                          style: TextStyle(
                            color: Theme.of(context).colorScheme.error,
                          ),
                        ),
                    ],
                  ),
                ),
        actions: [
          TextButton(
            onPressed:
                _busy && !_verified ? null : () => Navigator.pop(context),
            child: Text(_busy ? 'Свернуть' : 'Закрыть'),
          ),
          if (result == null)
            FilledButton(
              onPressed: _busy ? null : _install,
              child: const Text('Подключиться и установить'),
            ),
        ],
      ),
    );
  }
}

class ServerInstallResultDetails extends StatelessWidget {
  const ServerInstallResultDetails({super.key, required this.result});

  final ServerInstallResult result;

  @override
  Widget build(BuildContext context) {
    return SelectableText(
      [
        result.updated
            ? 'Сервер обновлён. Конфигурация и порты сохранены.'
            : 'Сервер установлен. Служба запущена.',
        if (result.panel case final panel?) 'Панель: $panel',
        if (result.password case final password?) ...[
          'Логин: ${result.panelUser ?? '—'}',
          'Пароль панели: $password',
        ],
        if (result.tunnelPassword case final password?)
          'Пароль подключения: $password',
      ].join('\n'),
    );
  }
}
