use crate::adapter_data::AdapterKind;
use crate::adapters::agy;

pub(in crate::adapters) fn hook(
    kind: AdapterKind,
    extra: &[String],
) -> Option<std::io::Result<()>> {
    if let Some(listed) = agy::gate_listed(kind, extra) {
        return Some(agy::gate(
            listed,
            std::io::stdin().lock(),
            std::io::stdout(),
        ));
    }
    crate::drivers::muse::gate::dispatch(kind, extra)
}
