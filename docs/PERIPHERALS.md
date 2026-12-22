# Periféricos (bateria do mouse e do headset)

Código: `src/periph.rs` (camadas + thread), `src/tabs/peripherals.rs` (aba + `peripherals_card` para a Home).
Nunca escreve nada em dispositivo: só leituras passivas / GET_REPORT padrão. Protocolo proprietário sem documentação = "sem leitura" + motivo.

## Camadas
1. **Windows**: `DEVPKEY_Device_BatteryLevel` `{104EA319-6EE2-4701-BD47-8DDBF425BBE5},2` (e `,3` carregando) via SetupAPI nos dispositivos presentes de classe Bluetooth/HIDClass/Mouse/MEDIA/AudioEndpoint/Keyboard/USB/Xbox.
2. **HID padrão**: interfaces com value caps da página 0x84/0x85, usos 0x65 (AbsoluteStateOfCharge) / 0x66 (RemainingCapacity); lê com `HidD_GetFeature`/`HidD_GetInputReport` (abre com acesso 0). Só layout "1 valor logo após o report id" (8/16 bits).
3. **Receptor Xenta** (`1D57:FA60/FA61/FA65`, coleção 0x0A:0x0, só entrada): o receptor transmite `03 <modelo> 40|41 <estado> <nível>` a cada ~2 s; o Deck só escuta (abre somente leitura). Estado 1 = na bateria, 2 = cheia, 3 = carregando. Exige dois quadros iguais seguidos (ao reconectar vem um 100% falso). Mouse dormindo mantém a última leitura com o horário.
4. **HeadsetControl** (opcional, só detecta; nunca baixa): `headsetcontrol.exe -b --output json` no PATH ou ao lado do Deck. https://github.com/Sapd/HeadsetControl

Amostragem: a cada 45 s com Home/aba visível; a cada 180 s só se o aviso de bateria baixa estiver ligado; thread dormindo (park) caso contrário. Aviso (toast) em 20% e 10%, uma vez por cruzamento, não avisa carregando. Config: `notify_battery` em settings.json (checkbox na aba).

## Esta máquina (enumeração real, 2026-12-22)
| Dispositivo | VID:PID | Interfaces HID (página:uso in/out/feature bytes) | Camada 1 | Camada 2 |
|---|---|---|---|---|
| Headset "H510-PRO Wireless headset" (dongle 2.4 GHz, Redragon Zeus/H510 PRO) | 040B:0897 | 0xF100:0x0 13/65/0 (vendor, tem output report); 0x0C:0x1 3/0/0 (consumer: volume/mute) | sem propriedade | sem 0x84/0x85 |
| Mouse "2.4G Wireless Device" (receptor Xenta/Beken; Windows mostra "HID-compliant mouse"/"USB Input Device") | 1D57:FA60 | 0x1:0x2 8/0/0; 0x1:0x80; 0x0C:0x1; 0x0A:0x0 5/0/0; 0x0B:0x0 0/0/64 (feature); teclado 0x1:0x6 x2 | sem propriedade | sem 0x84/0x85 |
| Teclado "MonsGeek Keyboard" (não é mouse; filtrado) | 3151:502D | vendor 0xFFFF | sem propriedade | sem 0x84/0x85 |
| "Unified Virtual HID" / Feizhi (HID virtual de software, filtrado) | 9512:9512 | — | — | — |
| F998 (interface de áudio Focusrite, não é periférico sem fio) | 1235:0003 | — | — | — |

Nenhum dispositivo expõe a propriedade de bateria do Windows nem a página HID de bateria. O **mouse** é lido pela camada 3 (Attack Shark X11, modelo 0x55; quadro real `03 55 40 01 55` = 85%). O **headset** segue "sem leitura".

## Protocolos proprietários
- 1D57:FA60 (Xenta): formato documentado em https://github.com/Kxinha/Attack-Shark-Battery-KDE (MIT) e https://github.com/krisgfx9/Wireless-Device-Battery-Monitor (GPL-3.0, usado só como referência do formato e dos códigos de modelo; nenhum código copiado).
- 040B:0897 (Redragon Zeus/H510 PRO): o receptor não repassa a bateria. Capturas USB de outros donos não mostram nenhum relatório de nível, e o projeto acima encerrou o pedido por "no readable battery channel" (https://github.com/krisgfx9/Wireless-Device-Battery-Monitor/issues/438). O nível só chega ao Windows com o headset ligado por Bluetooth.
