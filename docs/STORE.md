# Microsoft Store 배포 (2026-12-05 기준)

## 결론

- **올릴 수 있고, 유료로 팔 수 있습니다.** Store의 가격 모델은 Free, Freemium, Subscription, Paid 중에서 고릅니다 ([MS Learn](https://learn.microsoft.com/en-us/windows/apps/publish/publish-your-app/msi/price-and-availability)).
- **개인 개발자 등록은 무료입니다** (2025년 9월부터). 신분증 스캔과 셀카로 본인 인증을 하고, 신용카드는 필요 없습니다 ([Windows 개발자 블로그](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/)).
- **형식은 MSIX로 갑니다.** MSIX로 올리면 Microsoft가 인증을 통과한 패키지에 대신 서명해 주므로 코드 서명 인증서를 살 필요가 없습니다. MSI/EXE 설치 파일로 올리면 신뢰된 CA에서 받은 인증서로 직접 서명해야 하고, 자체 서명 인증서는 받아주지 않습니다 ([MS Learn: 코드 서명 옵션](https://learn.microsoft.com/windows/apps/package-and-deploy/code-signing-options)).
- **수수료:** Microsoft 결제로 팔면 수수료가 붙습니다. 2019년 약관 기준으로는 Store 안에서 찾아온 구매가 15%, 직접 링크로 들어온 구매가 5%였습니다. 현재 비율은 등록할 때 앱 개발자 계약서에서 확인해야 합니다.

## MSIX로 설치하면 달라지는 점

| | 포터블 zip | Store (MSIX) |
|---|---|---|
| 설치 위치 | 아무 폴더 | `C:\Program Files\WindowsApps` (읽기 전용) |
| 설정 저장 | `portable.txt`가 있으면 exe 옆 `data` | `%APPDATA%\MangaReadersRoom`. 실제로는 앱별 가상 폴더로 리디렉션됨 |
| 제거 | 폴더 삭제 | **설정까지 자동으로 지워짐.** 앱이 남긴 AppData와 레지스트리 쓰기를 Windows가 함께 제거 ([MS Learn](https://learn.microsoft.com/windows/msix/desktop/desktop-to-uwp-behind-the-scenes)) |
| 파일 연결 | 없음 (나중에 설치 프로그램으로) | "연결 프로그램" 목록에 나타남. 기본 앱은 사용자가 직접 정함 |
| 서명 | 없음 (SmartScreen 경고가 뜰 수 있음) | Microsoft가 서명 |

"깨끗한 설치·제거"라는 원래 목표만 놓고 보면 MSIX가 가장 깔끔합니다. 포터블 zip은 Store 밖에서 쓰는 사람을 위해 계속 함께 만듭니다.

## 저장소에 들어 있는 것

- `packaging/msix/AppxManifest.xml`: 매니페스트. 10개 언어를 선언하고, 전체 신뢰 데스크톱 앱(`runFullTrust`)으로 등록하며, 만화·텍스트 파일 형식을 "연결 프로그램"에 올립니다.
- `packaging/msix/Assets/`: 타일과 작업 표시줄 아이콘 (임시 디자인)
- `packaging/msix/build-msix.ps1`: `makeappx`로 `.msix`를 만듭니다. 버전은 `Cargo.toml`에서 가져오고, 네 번째 자리는 Store 규칙에 따라 0으로 둡니다.
- CI의 `windows` 작업이 `MangaReadersRoom-windows-x64-msix` 아티팩트를 올립니다.

## 올리는 순서

1. [Partner Center](https://partner.microsoft.com/dashboard)에 개인 계정으로 가입합니다 (무료, 본인 인증).
2. 새 앱을 만들고 이름을 예약합니다 (예: MangaReadersRoom).
3. **제품 관리 → 제품 ID**에 나오는 세 값을 GitHub 저장소의 **Settings → Secrets and variables → Actions → Variables**에 넣습니다.
   - `MSIX_IDENTITY_NAME` = Package/Identity/Name
   - `MSIX_PUBLISHER` = Package/Identity/Publisher (`CN=...`)
   - `MSIX_PUBLISHER_DISPLAY_NAME` = Package/Properties/PublisherDisplayName. 앱에 보이는 만든 사람 이름은 "Kelick - Directed by Human"로 통일합니다. Partner Center 계정의 게시자 표시 이름도 이 이름으로 맞춰야 스토어 검사를 통과합니다.
4. CI를 다시 돌리면 그 값으로 만든 `.msix`가 아티팩트로 나옵니다. 값을 넣지 않으면 테스트용 임시 값으로 만들어지는데, 그 패키지는 Store가 받아주지 않습니다.
5. 제출 화면에서 채울 것: 가격(예: 0.99달러, 원하면 무료 체험 기간), 판매할 국가, 연령 등급 설문, 언어별 설명, 스크린샷(최소 1장), 패키지 업로드.
6. 인증 심사를 통과하면 게시됩니다.

## 로컬에서 MSIX 동작 확인

서명되지 않은 `.msix`는 더블클릭으로 설치되지 않습니다. 개발자 모드를 켠 뒤 압축을 푼 폴더를 등록하는 방식으로 시험합니다.

```powershell
pwsh packaging/msix/build-msix.ps1
Add-AppxPackage -Register target\msix\AppxManifest.xml
```

## 미리 생각해볼 점

- **0.99달러 유료 vs 무료:** 유료로 하면 Store 검색에서 무료 앱보다 덜 눌립니다. 개인 프로젝트로 "올려보는 것"이 목적이면 유료에 무료 체험을 붙이거나, 무료로 올리고 후원 링크를 두는 방법도 있습니다. 어느 쪽이든 패키지는 같습니다.
- **아이콘은 임시**입니다. Store 목록에서는 아이콘과 스크린샷이 첫인상의 대부분이라, 정식으로 올리기 전에 다시 만드는 걸 권합니다.
- **PDF 지원을 붙이면** `pdfium.dll`이 패키지 안에 같이 들어갑니다. pdfium은 BSD 라이선스라 고지만 하면 유료 배포에 문제가 없습니다.
