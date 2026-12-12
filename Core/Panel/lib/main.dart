import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:web/web.dart' as web;

const fields = <String, Map<String, String>>{
  'RoVS': {
    'url': 'Адрес API ядра',
    'token': 'API-токен',
    'host': 'Публичный хост',
    'port': 'Порт',
    'hashes': 'Хеши звонков (если нужны)',
    'caPem': 'CA в формате PEM (для частного сертификата)',
  },
  'CSQTTR': {
    'url': 'Адрес API ядра',
    'token': 'API-токен',
    'host': 'Публичный хост',
    'port': 'Порт',
    'hashes': 'Хеши звонков (если нужны)',
    'caPem': 'CA в формате PEM (для частного сертификата)',
  },
  'ToTS': {
    'url': 'Адрес ToTS Management API',
    'token': 'Admin token',
    'provider': 'Провайдер',
    'providerData': 'Параметры провайдера (JSON)',
  },
  'Jorey': {
    'url': 'Адрес Jorey Management API',
    'token': 'Admin token Jorey',
    'wss': 'IP:порт WSS',
    'https': 'IP:порт HTTPS',
    'tlsName': 'DNS-имя в TLS-сертификате',
    'caPem': 'CA в формате PEM',
  },
};

const installableCores = ['RoVS', 'ToTS', 'MRTT'];

const externalCores = {
  'CSQTT 2.1.9 / 2.5': 'https://github.com/mikhail384/csqtt-prerelise',
  'WDTToR / WDTT': 'https://github.com/Endlad2/qWDTT',
  'MDTT': 'https://github.com/Endlad2/MRTT',
};

void main() => runApp(
  MaterialApp(
    debugShowCheckedModeBanner: false,
    title: 'LaLune Panel',
    theme: ThemeData(
      colorScheme: ColorScheme.fromSeed(
        seedColor: const Color(0xff5573ff),
        brightness: Brightness.dark,
      ),
      scaffoldBackgroundColor: Colors.transparent,
      cardTheme: CardThemeData(
        color: const Color(0xe8141c3d),
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(18),
          side: const BorderSide(color: Color(0xff303e70)),
        ),
      ),
      inputDecorationTheme: const InputDecorationTheme(
        border: OutlineInputBorder(),
      ),
    ),
    builder:
        (context, child) => DecoratedBox(
          decoration: BoxDecoration(
            color: const Color(0xff0c1125),
            image: DecorationImage(
              image: NetworkImage(
                Uri.base.resolve('/lalune-background.png').toString(),
              ),
              fit: BoxFit.cover,
              colorFilter: const ColorFilter.mode(
                Color(0xaa0c1125),
                BlendMode.srcOver,
              ),
            ),
          ),
          child: child,
        ),
    home: const Panel(),
  ),
);

typedef Record = Map<String, dynamic>;

class Panel extends StatefulWidget {
  const Panel({super.key});
  @override
  State<Panel> createState() => _PanelState();
}

class _PanelState extends State<Panel> {
  final token = TextEditingController();
  final http.Client client = http.Client();
  String? session;
  String? error;
  bool busy = false;
  int tab = 0;
  List<Record> configs = [];
  List<Record> groups = [];
  Record settings = {};
  Record metrics = {};
  Record online = {};
  Record coreJob = {};
  List<Record> presets = [];
  String logText = '';
  String terminalUrl = '';
  bool polling = false;
  Timer? timer;

  @override
  void initState() {
    super.initState();
    unawaited(refresh().catchError((Object _) {}));
  }

  @override
  void dispose() {
    timer?.cancel();
    client.close();
    token.dispose();
    super.dispose();
  }

  Future<Record> api(String path, {String method = 'GET', Record? body}) async {
    final request = http.Request(method, Uri.base.resolve('/api/$path'));
    final auth = session ?? token.text.trim();
    if (auth.isNotEmpty) request.headers['Authorization'] = 'Bearer $auth';
    if (body != null) {
      request.headers['Content-Type'] = 'application/json';
      request.bodyBytes = utf8.encode(jsonEncode(body));
    }
    final response = await http.Response.fromStream(
      await client.send(request),
    ).timeout(const Duration(minutes: 2));
    final result = jsonDecode(utf8.decode(response.bodyBytes)) as Record;
    if (response.statusCode >= 400) {
      throw StateError(
        result['error']?.toString() ?? 'HTTP ${response.statusCode}',
      );
    }
    return result;
  }

  Future<void> run(Future<void> Function() task) async {
    if (busy) return;
    setState(() {
      busy = true;
      error = null;
    });
    try {
      await task();
    } catch (e) {
      if (mounted)
        setState(
          () => error = e is StateError ? e.message : 'Панель недоступна',
        );
    } finally {
      if (mounted) setState(() => busy = false);
    }
  }

  Future<void> refresh() async {
    final results = await Future.wait([
      api('configs'),
      api('groups'),
      api('settings'),
    ]);
    if (!mounted) return;
    setState(() {
      session ??= token.text.trim();
      configs = List<Record>.from(results[0]['configs'] as List);
      groups = List<Record>.from(results[1]['groups'] as List);
      settings = results[2];
    });
    token.clear();
    timer ??= Timer.periodic(const Duration(seconds: 3), (_) => poll());
    unawaited(poll());
  }

  Future<void> poll() async {
    if (session == null ||
        polling ||
        (tab != 0 && tab != 1 && tab != 2 && tab != 3 && tab != 4))
      return;
    polling = true;
    final selected = tab;
    try {
      final result = await api(switch (selected) {
        0 => 'metrics',
        1 => 'online',
        2 => 'host/install',
        3 => 'logs',
        _ => 'terminal',
      });
      if (!mounted || session == null) return;
      final installationFinished =
          selected == 2 &&
          result['state'] == 'done' &&
          coreJob['state'] != 'done';
      setState(() {
        if (selected == 0) metrics = result;
        if (selected == 1) online = (result['active'] as Record?) ?? {};
        if (selected == 2) coreJob = result;
        if (installationFinished) {
          unawaited(
            api('settings')
                .then((settingsResult) {
                  if (mounted) setState(() => settings = settingsResult);
                })
                .catchError((Object _) {}),
          );
        }
        if (selected == 3) logText = result['text'] as String? ?? '';
        if (selected == 4) terminalUrl = result['url'] as String? ?? '';
      });
    } catch (_) {
      if (mounted && session != null) {
        setState(() {
          if (selected == 0) metrics = {};
          if (selected == 1) online = {};
        });
      }
    } finally {
      polling = false;
    }
  }

  Future<void> addGroup() async {
    final value = await showDialog<Record>(
      context: context,
      builder: (_) => const EditForm('Создать группу', {'name': 'Имя группы'}),
    );
    if (value != null && mounted) {
      await run(() async {
        await api('groups', method: 'POST', body: value);
        await refresh();
      });
    }
  }

  Future<void> addConfig() async {
    try {
      final response = await api('provider-presets');
      presets = List<Record>.from(response['presets'] as List);
    } catch (_) {
      presets = [];
    }
    if (!mounted) return;
    final value = await showDialog<Record>(
      context: context,
      builder: (_) => ClientWizard(presets: presets),
    );
    if (value != null && mounted) {
      await run(() async {
        final created = await api('configs', method: 'POST', body: value);
        await refresh();
        if (mounted) await details(created);
      });
    }
  }

  Future<void> editSettings(String protocol) async {
    final value = await showDialog<Record>(
      context: context,
      builder:
          (_) => EditForm(
            protocol,
            fields[protocol]!,
            initial: (settings[protocol] as Record?) ?? {},
          ),
    );
    if (value != null && mounted) {
      await run(() async {
        await api('settings/$protocol', method: 'PUT', body: value);
        await refresh();
      });
    }
  }

  Future<void> copy(String value) async {
    await Clipboard.setData(ClipboardData(text: value));
    if (mounted) {
      ScaffoldMessenger.of(
        context,
      ).showSnackBar(const SnackBar(content: Text('Скопировано')));
    }
  }

  String expiration(Record record) {
    final expiry = (record['expiry'] as num).toInt();
    if (expiry == 0) return 'Бессрочно';
    final date = DateTime.fromMillisecondsSinceEpoch(
      (expiry - 1) * 1000,
      isUtc: true,
    );
    return '${date.day.toString().padLeft(2, '0')}.${date.month.toString().padLeft(2, '0')}.${date.year}';
  }

  Widget configTile(Record record) => Card(
    child: ListTile(
      leading: const CircleAvatar(child: Icon(Icons.key, size: 18)),
      title: Text(record['name'] as String),
      subtitle: Text(
        [
          '${record['protocol']} · ${expiration(record)}',
          if (record['quota_bytes'] != null)
            'Лимит ${bytes(record['quota_bytes'])}',
          if (record['quota_reached'] == 1) 'Доступ приостановлен',
        ].join(' · '),
      ),
      trailing: const Icon(Icons.chevron_right),
      onTap: () => details(record),
    ),
  );

  Future<void> editClient(Record record) async {
    final edits = await showDialog<Record>(
      context: context,
      builder:
          (_) => EditForm(
            'Настройки клиента',
            const {'name': 'Имя клиента'},
            initial: record,
            groups: groups,
            onlyGroup: true,
          ),
    );
    if (edits != null && mounted) {
      await run(() async {
        await api('configs/${record['id']}', method: 'PUT', body: edits);
        await refresh();
      });
    }
  }

  Future<void> details(Record record) {
    final publicUrl =
        Uri.base.resolve(record['subscription'] as String).toString();
    final link = record['link'] as String;
    final upstreamExpiry = record['upstream_expiry'];
    return showDialog<void>(
      context: context,
      builder:
          (context) => AlertDialog(
            title: Text(record['name'] as String),
            content: SizedBox(
              width: 560,
              child: SingleChildScrollView(
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('${record['protocol']} · ${expiration(record)}'),
                    if (upstreamExpiry is String && upstreamExpiry.isNotEmpty)
                      Text('Срок на сервере ToTS — $upstreamExpiry'),
                    const SizedBox(height: 18),
                    Text(
                      'Ссылка управления подпиской',
                      style: Theme.of(context).textTheme.titleSmall,
                    ),
                    Row(
                      children: [
                        Expanded(child: SelectableText(publicUrl)),
                        IconButton(
                          onPressed: () => copy(publicUrl),
                          icon: const Icon(Icons.copy),
                          tooltip: 'Скопировать ссылку',
                        ),
                      ],
                    ),
                    const SizedBox(height: 16),
                    Text(
                      'Конфиг для подключения',
                      style: Theme.of(context).textTheme.titleSmall,
                    ),
                    SelectableText(link),
                  ],
                ),
              ),
            ),
            actions: [
              TextButton(
                onPressed: () {
                  Navigator.pop(context);
                  editClient(record);
                },
                child: const Text('Настройки клиента'),
              ),

              TextButton(
                onPressed: () => copy(link),
                child: const Text('Скопировать конфиг'),
              ),
              FilledButton(
                onPressed: () => Navigator.pop(context),
                child: const Text('Закрыть'),
              ),
            ],
          ),
    );
  }

  Widget clients() {
    final loose = configs.where((record) => record['group_id'] == null);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Wrap(
          spacing: 12,
          runSpacing: 10,
          children: [
            FilledButton.icon(
              onPressed: busy ? null : addConfig,
              icon: const Icon(Icons.add),
              label: const Text('Создать конфиг'),
            ),
            OutlinedButton.icon(
              onPressed: busy ? null : addGroup,
              icon: const Icon(Icons.create_new_folder_outlined),
              label: const Text('Создать группу'),
            ),
          ],
        ),
        const SizedBox(height: 12),
        Text('Пользователей: ${configs.length}'),
        if (online.isNotEmpty)
          Text(
            online.entries
                .map(
                  (entry) =>
                      '${entry.key} онлайн: ${entry.value ?? 'нет данных'}',
                )
                .join(' · '),
          ),
        const SizedBox(height: 18),
        if (configs.isEmpty && groups.isEmpty)
          const Card(child: ListTile(title: Text('Клиентов пока нет'))),
        for (final group in groups)
          Card(
            child: ExpansionTile(
              leading: const Icon(Icons.folder_outlined),
              title: Text(group['name'] as String),
              children:
                  configs
                      .where((c) => c['group_id'] == group['id'])
                      .map(configTile)
                      .toList(),
            ),
          ),
        ...loose.map(configTile),
      ],
    );
  }

  String bytes(dynamic raw, {bool rate = false}) {
    if (raw is! num) return '—';
    var value = raw.toDouble();
    var unit = 0;
    const units = ['Б', 'КиБ', 'МиБ', 'ГиБ', 'ТиБ'];
    while (value >= 1024 && unit < units.length - 1) {
      value /= 1024;
      unit++;
    }
    return '${value.toStringAsFixed(unit == 0 ? 0 : 1)} ${units[unit]}${rate ? '/с' : ''}';
  }

  Widget dashboard() {
    final net = metrics['network'] as Record? ?? {};
    final swap = metrics['swap'] as Record? ?? {};
    final memory = metrics['memory'] as Record? ?? {};
    final disk = metrics['disk'] as Record? ?? {};
    String percentage(dynamic value) =>
        value is num ? '${value.toStringAsFixed(1)}%' : '—';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          metrics['scope'] == 'host'
              ? 'Состояние VPS'
              : 'Состояние среды панели',
          style: Theme.of(context).textTheme.headlineSmall,
        ),
        metric(
          Icons.memory,
          'Процессор',
          'Система ${percentage(metrics['cpu'])} · процесс панели ${percentage(metrics['process_cpu'])}',
        ),
        metric(
          Icons.developer_board,
          'Оперативная память',
          '${bytes(memory['used'])} из ${bytes(memory['total'])} · панель ${bytes(metrics['process_memory'])}',
        ),
        metric(
          Icons.storage,
          'Диск',
          '${bytes(disk['used'])} из ${bytes(disk['total'])}',
        ),
        if ((swap['total'] as num? ?? 0) > 0)
          metric(
            Icons.swap_vert,
            'Подкачка',
            '${bytes(swap['used'])} из ${bytes(swap['total'])}',
          )
        else if (metrics['can_create_swap'] == true)
          OutlinedButton.icon(
            onPressed: busy ? null : createSwap,
            icon: const Icon(Icons.swap_vert),
            label: const Text('Создать файл подкачки'),
          ),
        metric(
          Icons.speed,
          'Сеть · ${net['interface'] ?? '—'}',
          '↓ ${bytes(net['rx_rate'], rate: true)}   ↑ ${bytes(net['tx_rate'], rate: true)}\n'
              'Получено ${bytes(net['rx'])} · отправлено ${bytes(net['tx'])}',
        ),
      ],
    );
  }

  Widget metric(IconData icon, String title, String value) => Card(
    child: ListTile(
      leading: Icon(icon),
      title: Text(title),
      subtitle: Text(value),
    ),
  );

  Future<void> createSwap() async {
    final size = await showDialog<int>(
      context: context,
      builder:
          (context) => SimpleDialog(
            title: const Text('Размер файла подкачки'),
            children: [
              for (final size in [1, 2, 4, 8, 16])
                SimpleDialogOption(
                  onPressed: () => Navigator.pop(context, size),
                  child: Text('$size ГиБ'),
                ),
            ],
          ),
    );
    if (size != null && mounted) {
      await run(() async {
        await api('host/swap', method: 'POST', body: {'gib': size});
        await poll();
      });
    }
  }

  Future<void> installCore(String protocol) async {
    final value = await showDialog<Record>(
      context: context,
      builder:
          (_) => EditForm(
            protocol == 'all'
                ? 'Установить все доступные ядра'
                : 'Установить $protocol',
            const {'host': 'Публичный IPv4 VPS (если нужно задать вручную)'},
          ),
    );
    if (value == null || !mounted) return;
    await run(() async {
      final result = await api(
        'host/install',
        method: 'POST',
        body: {'protocol': protocol, ...value},
      );
      if (mounted) setState(() => coreJob = result);
    });
  }

  Widget coreProgress() {
    final items = List<Record>.from(coreJob['items'] as List? ?? const []);
    return Card(
      child: Column(
        children: [
          for (final item in items)
            ListTile(
              title: Text(item['protocol'] as String),
              subtitle: SelectableText(
                [
                  switch (item['state']) {
                    'done' => 'Ядро запущено',
                    'error' => item['error'] as String,
                    'running' => 'Установка…',
                    _ => 'В очереди',
                  },
                  if (item['result'] case final Record result) ...[
                    if (result['configured'] == true) 'API управления настроен',
                    if (result['configuration_error'] case final String error)
                      error,
                    if (result['address'] case final String address) address,
                    if (result['connection_password']
                        case final String password)
                      'Пароль подключения: $password',
                    if (result['panel'] case final String address)
                      '$address${result['panel_path'] ?? ''}',
                    if (result['login'] case final String login)
                      'Логин: $login',
                    if (result['password'] case final String password)
                      'Пароль панели: $password',
                  ],
                ].join('\n'),
              ),
            ),
        ],
      ),
    );
  }

  Widget logs() => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      OutlinedButton.icon(
        onPressed:
            logText.isEmpty
                ? null
                : () {
                  final link =
                      web.HTMLAnchorElement()
                        ..href =
                            Uri.dataFromString(
                              logText,
                              mimeType: 'text/plain',
                              encoding: utf8,
                            ).toString()
                        ..download = 'lalune-server-logs.txt';
                  link.click();
                },
        icon: const Icon(Icons.download_outlined),
        label: const Text('Скачать .txt'),
      ),
      Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: SelectableText(
            logText.isEmpty ? 'Журнал пока пуст' : logText,
            style: const TextStyle(fontFamily: 'monospace', fontSize: 13),
          ),
        ),
      ),
    ],
  );

  Widget terminal() {
    if (terminalUrl.isEmpty) {
      return const Card(
        child: ListTile(
          leading: Icon(Icons.terminal),
          title: Text('Терминал VPS'),
          subtitle: Text('Встроенный терминал пока не настроен на сервере.'),
        ),
      );
    }
    final uri = Uri.base.resolve(terminalUrl);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        const Text('Введи учётные данные root в окне терминала.'),
        const SizedBox(height: 12),
        SizedBox(
          height: 520,
          child: HtmlElementView.fromTagName(
            key: ValueKey(uri.toString()),
            tagName: 'iframe',
            onElementCreated: (element) {
              final frame = element as web.HTMLIFrameElement;
              frame.src = uri.toString();
              frame.title = 'Терминал VPS';
              frame.style.border = '0';
            },
          ),
        ),
      ],
    );
  }

  Widget about() {
    const goal =
        'https://www.donationalerts.com/widget/goal/10119280?token=RzwOycyeEyFmf52Au7jU';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        metric(Icons.person_outline, 'Автор', '@Endlad7373'),
        for (final link
            in const {
              'Поддержать проект': 'https://www.donationalerts.com/r/Endlad',
              'Канал Telegram': 'https://t.me/endlad_new',
              'Сообщество': 'https://t.me/lalune_community',
              'Цель сбора': goal,
            }.entries)
          Card(
            child: ListTile(
              title: Text(link.key),
              trailing: const Icon(Icons.open_in_new),
              onTap:
                  () => web.window.open(
                    link.value,
                    '_blank',
                    'noopener,noreferrer',
                  ),
            ),
          ),
        SizedBox(
          height: 180,
          child: HtmlElementView.fromTagName(
            tagName: 'iframe',
            onElementCreated: (element) {
              final frame = element as web.HTMLIFrameElement;
              frame.src = goal;
              frame.title = 'Цель сбора';
              frame.style.border = '0';
            },
          ),
        ),
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final signedIn = session != null;
    return Scaffold(
      appBar: AppBar(
        title: const Text('LaLune Panel'),
        actions:
            signedIn
                ? [
                  IconButton(
                    onPressed: busy ? null : () => run(refresh),
                    tooltip: 'Обновить',
                    icon: const Icon(Icons.refresh),
                  ),
                  if (session?.isNotEmpty == true)
                    IconButton(
                      onPressed:
                          busy
                              ? null
                              : () => setState(() {
                                session = null;
                                error = null;
                                configs = [];
                                groups = [];
                                settings = {};
                              }),
                      tooltip: 'Выйти',
                      icon: const Icon(Icons.logout),
                    ),
                ]
                : null,
      ),
      body: Center(
        child: ConstrainedBox(
          constraints: BoxConstraints(maxWidth: signedIn ? 880 : 460),
          child: ListView(
            padding: const EdgeInsets.all(24),
            children: [
              if (signedIn)
                Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: [
                    for (final (index, name) in const [
                      (0, 'Главная'),
                      (1, 'Пользователи'),
                      (2, 'Ядра'),
                      (3, 'Логи'),
                      (4, 'Терминал'),
                      (5, 'О проекте'),
                    ])
                      ChoiceChip(
                        label: Text(name),
                        selected: tab == index,
                        onSelected: (_) {
                          setState(() => tab = index);
                          unawaited(poll());
                        },
                      ),
                  ],
                ),
              if (busy) const LinearProgressIndicator(),
              if (error != null)
                ListTile(
                  leading: const Icon(Icons.error_outline),
                  title: Text(error!),
                ),
              const SizedBox(height: 12),
              if (!signedIn) ...[
                TextField(
                  controller: token,
                  obscureText: true,
                  decoration: const InputDecoration(labelText: 'Токен панели'),
                  onSubmitted: (_) => run(refresh),
                ),
                const SizedBox(height: 12),
                FilledButton(
                  onPressed: busy ? null : () => run(refresh),
                  child: const Text('Войти'),
                ),
              ] else if (tab == 0)
                dashboard()
              else if (tab == 1)
                clients()
              else if (tab == 3)
                logs()
              else if (tab == 4)
                terminal()
              else if (tab == 5)
                about()
              else ...[
                if (metrics['can_install'] == true)
                  Wrap(
                    spacing: 8,
                    children: [
                      FilledButton.icon(
                        onPressed:
                            busy || coreJob['state'] == 'running'
                                ? null
                                : () => installCore('all'),
                        icon: const Icon(Icons.download),
                        label: const Text('Установить все доступные ядра'),
                      ),
                      for (final protocol in installableCores)
                        OutlinedButton(
                          onPressed:
                              busy || coreJob['state'] == 'running'
                                  ? null
                                  : () => installCore(protocol),
                          child: Text('Установить $protocol'),
                        ),
                    ],
                  ),
                if ((coreJob['items'] as List?)?.isNotEmpty == true)
                  coreProgress(),
                if ((settings['MRTT'] as Record?)?.isNotEmpty == true)
                  const Card(
                    child: ListTile(
                      title: Text('MRTT'),
                      subtitle: Text('Локальный API управления настроен'),
                    ),
                  ),
                ...fields.keys.map(
                  (protocol) => Card(
                    child: ListTile(
                      title: Text(protocol),
                      subtitle: Text(
                        (settings[protocol] as Record?)?.isNotEmpty == true
                            ? 'Сервер настроен'
                            : 'Требуется настройка сервера',
                      ),
                      trailing: const Icon(Icons.edit_outlined),
                      onTap: busy ? null : () => editSettings(protocol),
                    ),
                  ),
                ),
                for (final core in externalCores.entries)
                  Card(
                    child: ListTile(
                      title: Text(core.key),
                      subtitle: const Text('Штатное развёртывание'),
                      trailing: const Icon(Icons.open_in_new),
                      onTap:
                          () => web.window.open(
                            core.value,
                            '_blank',
                            'noopener,noreferrer',
                          ),
                    ),
                  ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class ClientWizard extends StatefulWidget {
  const ClientWizard({super.key, required this.presets});
  final List<Record> presets;

  @override
  State<ClientWizard> createState() => _ClientWizardState();
}

class _ClientWizardState extends State<ClientWizard> {
  final name = TextEditingController(
    text: 'Клиент ${100 + Random.secure().nextInt(900)}',
  );
  final provider = TextEditingController();
  final data = TextEditingController();
  final presetName = TextEditingController();
  final days = TextEditingController(text: '30');
  final traffic = TextEditingController(text: '0');
  var protocol = 'RoVS';
  String? preset;
  var step = 0;

  @override
  void dispose() {
    for (final controller in [
      name,
      provider,
      data,
      presetName,
      days,
      traffic,
    ]) {
      controller.dispose();
    }
    super.dispose();
  }

  void advance() {
    if (step < 3) {
      setState(() => step++);
      return;
    }
    Navigator.pop(context, <String, dynamic>{
      'name': name.text.trim(),
      'protocol': protocol,
      'days': int.tryParse(days.text.trim()) ?? -1,
      if (protocol == 'RoVS')
        'traffic_gib': int.tryParse(traffic.text.trim()) ?? -1,
      if (preset != null) 'preset_id': preset,
      'provider_options':
          protocol == 'ToTS'
              ? {
                'provider': provider.text.trim(),
                'providerData': data.text.trim(),
              }
              : {'hashes': data.text.trim()},
      'preset_label': presetName.text.trim(),
    });
  }

  @override
  Widget build(BuildContext context) {
    final supported = protocol != 'Jorey';
    return AlertDialog(
      title: Text('Новый пользователь · ${step + 1}/4'),
      scrollable: true,
      content: SizedBox(
        width: 380,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (step == 0) ...[
              TextField(
                controller: name,
                decoration: const InputDecoration(labelText: 'Имя клиента'),
              ),
              const SizedBox(height: 14),
              DropdownButtonFormField<String>(
                initialValue: protocol,
                isExpanded: true,
                decoration: const InputDecoration(labelText: 'Протокол'),
                items: [
                  for (final key in fields.keys)
                    DropdownMenuItem(value: key, child: Text(key)),
                ],
                onChanged:
                    (value) => setState(() {
                      protocol = value ?? protocol;
                      preset = null;
                      provider.clear();
                      data.clear();
                      presetName.clear();
                    }),
              ),
            ],
            if (step == 1 && supported) ...[
              if (protocol == 'ToTS')
                TextField(
                  controller: provider,
                  enabled: preset == null,
                  decoration: const InputDecoration(
                    labelText: 'Провайдер (по умолчанию из настроек ядра)',
                  ),
                ),
              const SizedBox(height: 12),
              TextField(
                controller: data,
                enabled: preset == null,
                maxLines: 3,
                decoration: InputDecoration(
                  labelText:
                      protocol == 'ToTS'
                          ? 'Параметры провайдера в JSON'
                          : 'Хеши ВК',
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: presetName,
                decoration: const InputDecoration(
                  labelText: 'Сохранить набор под именем',
                ),
              ),
              const SizedBox(height: 12),
              DropdownButtonFormField<String>(
                initialValue: preset ?? '',
                isExpanded: true,
                decoration: const InputDecoration(
                  labelText: 'Сохранённые наборы',
                ),
                items: [
                  const DropdownMenuItem(
                    value: '',
                    child: Text('Новые параметры'),
                  ),
                  for (final entry in widget.presets.where(
                    (entry) => entry['protocol'] == protocol,
                  ))
                    DropdownMenuItem(
                      value: entry['id'] as String,
                      child: Text(entry['label'] as String),
                    ),
                ],
                onChanged:
                    (value) =>
                        setState(() => preset = value == '' ? null : value),
              ),
            ],
            if (step == 1 && !supported)
              const Text('Jorey берёт параметры соединения из настроек ядра.'),
            if (step == 2)
              TextField(
                controller: days,
                keyboardType: TextInputType.number,
                decoration: const InputDecoration(
                  labelText: 'Действует дней',
                  helperText: '0 — бессрочно',
                ),
              ),
            if (step == 3)
              if (protocol == 'RoVS')
                TextField(
                  controller: traffic,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    labelText: 'Лимит трафика, ГиБ',
                    helperText:
                        '0 — без лимита. Проверка счётчика каждые 10 секунд.',
                    helperMaxLines: 3,
                  ),
                )
              else
                const Text(
                  'Для этого ядра лимит трафика через панель недоступен.',
                ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed:
              () => step == 0 ? Navigator.pop(context) : setState(() => step--),
          child: Text(step == 0 ? 'Отмена' : 'Назад'),
        ),
        FilledButton(
          onPressed: advance,
          child: Text(step < 3 ? 'Далее' : 'Создать'),
        ),
      ],
    );
  }
}

class EditForm extends StatefulWidget {
  const EditForm(
    this.title,
    this.fields, {
    this.initial = const {},
    this.groups,
    this.onlyGroup = false,
    super.key,
  });
  final String title;
  final Map<String, String> fields;
  final Record initial;
  final List<Record>? groups;
  final bool onlyGroup;
  @override
  State<EditForm> createState() => _EditFormState();
}

class _EditFormState extends State<EditForm> {
  late final controllers = {
    for (final key in widget.fields.keys)
      key: TextEditingController(text: widget.initial[key]?.toString()),
  };
  String protocol = 'RoVS';
  late String group = (widget.initial['group_id'] as String?) ?? '';

  @override
  void dispose() {
    for (final controller in controllers.values) {
      controller.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AlertDialog(
    title: Text(widget.title),
    content: SizedBox(
      width: 520,
      child: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (widget.groups != null) ...[
              if (!widget.onlyGroup)
                DropdownButtonFormField<String>(
                  initialValue: protocol,
                  decoration: const InputDecoration(labelText: 'Протокол'),
                  items: [
                    for (final p in fields.keys)
                      DropdownMenuItem(value: p, child: Text(p)),
                  ],
                  onChanged: (value) => setState(() => protocol = value!),
                ),
              const SizedBox(height: 12),
              DropdownButtonFormField<String>(
                initialValue: group,
                decoration: const InputDecoration(labelText: 'Группа'),
                items: [
                  const DropdownMenuItem(value: '', child: Text('Без группы')),
                  for (final g in widget.groups!)
                    DropdownMenuItem(
                      value: g['id'] as String,
                      child: Text(g['name'] as String),
                    ),
                ],
                onChanged: (value) => setState(() => group = value!),
              ),
              const SizedBox(height: 12),
            ],
            for (final entry in widget.fields.entries)
              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: TextField(
                  controller: controllers[entry.key],
                  decoration: InputDecoration(labelText: entry.value),
                  maxLines:
                      const {'providerData', 'caPem'}.contains(entry.key)
                          ? 4
                          : 1,
                  obscureText: const {'token', 'psk'}.contains(entry.key),
                ),
              ),
          ],
        ),
      ),
    ),
    actions: [
      TextButton(
        onPressed: () => Navigator.pop(context),
        child: const Text('Отмена'),
      ),
      FilledButton(
        onPressed:
            () => Navigator.pop(context, <String, dynamic>{
              for (final entry in controllers.entries)
                entry.key: entry.value.text,
              if (widget.groups != null) 'protocol': protocol,
              if (widget.groups != null) 'group_id': group,
            }),
        child: const Text('Сохранить'),
      ),
    ],
  );
}
